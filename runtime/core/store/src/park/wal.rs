//! Validates the bounded WAL before SQLite can discard its tail on recovery.

use std::{
    fs::OpenOptions,
    io::{self, BufReader, Read, Seek},
    path::Path,
};

use crate::binding::{Error, Result, WAL_PAGE_BOUND};

use super::{lock::sidecar, synced::Synced};

pub(super) const HEADER: usize = 32;
const FRAME_HEADER: usize = 24;
const VERSION: u32 = 3_007_000;

/// Verifies each complete frame in checksum order and returns bytes read.
pub(crate) fn validate(path: &Path) -> Result<u64> {
    inspect(path, true)
}

/// A parked reader can ignore the uncommitted tail. Only the next
/// exclusive writer may truncate it before appending frames.
pub(crate) fn inspect(path: &Path, repair: bool) -> Result<u64> {
    // Read the record first. A concurrent writer can then only extend the
    // WAL past it, never leave the WAL short of it.
    let synced = Synced::read(path);
    let mut file = match OpenOptions::new()
        .read(true)
        .write(repair)
        .open(sidecar(path, "-wal"))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let len = file.metadata()?.len();
    if len < HEADER as u64 {
        if repair && len != 0 {
            file.set_len(0)?;
            file.sync_all()?;
        }
        return Ok(0);
    }
    let mut header = [0; HEADER];
    file.read_exact(&mut header)?;
    let error = |offset| Error::WalCorrupt { offset };
    let synced_end = synced.map(|record| record.end(&header[16..24]));
    let mut checksum = Checksum::new(match be(&header[..4]) {
        0 if synced_end > Some(0) => return Err(error(0)),
        0 if !repair => return Ok(HEADER as u64),
        0 => {
            file.set_len(0)?;
            file.sync_all()?;
            return Ok(HEADER as u64);
        }
        0x377f_0682 => false,
        0x377f_0683 => true,
        _ => return Err(error(0)),
    });
    checksum.add(&header[..24]);
    let page_size = be(&header[8..12]) as usize;
    if be(&header[4..8]) != VERSION
        || !(512..=65_536).contains(&page_size)
        || !page_size.is_power_of_two()
        || !checksum.matches(&header[24..])
    {
        return Err(error(0));
    }

    let mut frame = vec![0; FRAME_HEADER + page_size];
    let frame_size = frame.len() as u64;
    let frames = (len - HEADER as u64) / frame_size;
    if frames > WAL_PAGE_BOUND {
        return Err(error(HEADER as u64 + WAL_PAGE_BOUND * frame_size));
    }
    // Limit read-ahead below the buffer so it stops at the last complete
    // frame, including when the WAL holds only a header and a partial frame.
    let mut reader = BufReader::new(file.by_ref().take(frames * frame_size));
    let mut committed_end = HEADER as u64;
    let mut damaged = None;
    let mut damaged_commit_ended = false;
    for item in 0..frames {
        let offset = HEADER as u64 + item * frame_size;
        reader.read_exact(&mut frame)?;
        // The VFS can invalidate the entire unsynced suffix with one zero page number.
        let stop = be(&frame[..4]) == 0;
        if stop && synced_end.is_none() {
            break;
        }
        checksum.add(&frame[..8]);
        checksum.add(&frame[FRAME_HEADER..]);
        let same_cycle = frame[8..16] == header[16..24];
        if stop || !same_cycle || !checksum.matches(&frame[16..24]) {
            damaged.get_or_insert(offset);
        }
        let commit = be(&frame[4..8]) != 0;
        let Some(first) = damaged else {
            if commit {
                committed_end = offset + frame_size;
            }
            continue;
        };
        if synced_end.is_none() {
            // Without a record, any damaged commit may have been acknowledged.
            if commit {
                return Err(error(first));
            }
        } else if same_cycle {
            // A writer syncs each commit before it writes the next, so a frame
            // after the damaged commit shows that its sync returned.
            if damaged_commit_ended {
                return Err(error(first));
            }
            damaged_commit_ended = commit;
        }
    }
    if synced_end.is_some_and(|end| committed_end < end) {
        return Err(error(damaged.unwrap_or(committed_end)));
    }
    // Remove the ignored bytes before a later crash can leave a new frame
    // header above an old payload at the same physical offset.
    let bytes_read = file.stream_position()?;
    if repair && committed_end < len {
        file.set_len(committed_end)?;
        file.sync_all()?;
    }
    Ok(bytes_read)
}

/// SQLite's cumulative WAL checksum, which the synced record also uses.
pub(super) struct Checksum {
    big_endian: bool,
    pub(super) words: [u32; 2],
}

impl Checksum {
    pub(super) fn new(big_endian: bool) -> Self {
        Self {
            big_endian,
            words: [0; 2],
        }
    }

    pub(super) fn add(&mut self, bytes: &[u8]) {
        let (pairs, remainder) = bytes.as_chunks::<8>();
        assert!(remainder.is_empty());
        let word = |bytes: &[u8]| {
            let bytes = bytes.try_into().expect("checksum word");
            if self.big_endian {
                u32::from_be_bytes(bytes)
            } else {
                u32::from_le_bytes(bytes)
            }
        };
        let [mut a, mut b] = self.words;
        for pair in pairs {
            a = a.wrapping_add(word(&pair[..4])).wrapping_add(b);
            b = b.wrapping_add(word(&pair[4..])).wrapping_add(a);
        }
        self.words = [a, b];
    }

    pub(super) fn matches(&self, stored: &[u8]) -> bool {
        self.words == [be(&stored[..4]), be(&stored[4..])]
    }
}

fn be(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("WAL word"))
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, fs};

    use commonfabric_core_ir::{
        bundle::content_hash,
        plan::{ExecutablePlan, Header, LineageId, ProfileHash},
    };

    use super::*;
    use crate::{
        binding::{SourceBundleRecord, SourcePlan, Work},
        park::{ParkedSpace, SpaceLifecycle},
    };

    const MIB: usize = 1024 * 1024;

    fn empty_plan() -> ExecutablePlan {
        ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: LineageId([1; 32]),
            },
            types: vec![],
            relations: BTreeMap::new(),
            inputs: BTreeMap::new(),
            queries: BTreeMap::new(),
            views: BTreeMap::new(),
            constants: vec![],
            functions: vec![],
            handlers: BTreeMap::new(),
            rules: BTreeMap::new(),
            effects: BTreeMap::new(),
            templates: BTreeMap::new(),
            sub_plans: BTreeMap::new(),
            policies: BTreeMap::new(),
            labels: BTreeMap::new(),
            interface: Default::default(),
        }
    }

    fn reopen(with_source: bool) -> Work {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        let open = space.open_writer(0, |_| Ok(())).unwrap();
        let plan = empty_plan();
        if with_source {
            let bytes = vec![b'x'; MIB];
            let bundle = SourceBundleRecord {
                bundle_hash: content_hash(&bytes),
                entry: "main.ts".into(),
                compiler_version: "compiler".into(),
                bytes,
            };
            let root = SourcePlan {
                plan: &plan,
                entry: &bundle.entry,
                export: "default",
                debug: None,
            };
            open.install_plans_with_source(&[root], &bundle, None)
                .unwrap();
        } else {
            open.install_plan(&plan).unwrap();
        }
        drop(space);
        let len = fs::metadata(sidecar(&path, "-wal")).unwrap().len();
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        let work = space.open_space(0, |_| Ok(())).unwrap().take_work();
        assert_eq!(work.wal_validation_bytes, len);
        work
    }

    #[test]
    fn unparked_source_reads_at_most_two_wal_passes_on_reopen() {
        let plain = reopen(false);
        let source = reopen(true);
        let growth = source.wal_validation_bytes - plain.wal_validation_bytes;
        let extra = source.bytes_read - plain.bytes_read;
        eprintln!("Unparked wake without source {plain:?}, with 1 MiB {source:?}");
        // Allow 64 KiB for page headers and the bundle's metadata and indexes.
        assert!((MIB as u64..=MIB as u64 + 64 * 1024).contains(&growth));

        // Each extra frame pays for strict validation and SQLite's index rebuild.
        assert!(
            extra <= 2 * growth,
            "{extra} extra bytes for {growth} bytes of WAL"
        );
    }

    #[test]
    fn validation_discards_an_incomplete_frame_without_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        space.open_writer(0, |_| Ok(())).unwrap();
        drop(space);

        let wal = OpenOptions::new()
            .write(true)
            .open(sidecar(&path, "-wal"))
            .unwrap();
        let len = wal.metadata().unwrap().len();
        assert!(len > HEADER as u64);
        wal.set_len(len + 511).unwrap();
        let read = validate(&path).unwrap();
        assert_eq!(wal.metadata().unwrap().len(), len);
        assert_eq!(read, len);
    }
}
