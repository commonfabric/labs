//! Validates the bounded WAL before SQLite can discard its tail on recovery.

use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, Read, Seek},
    path::Path,
};

use crate::binding::{Error, Result, WAL_PAGE_BOUND};

use super::{lock::sidecar, synced::Synced};

pub(super) const HEADER: usize = 32;
const FRAME_HEADER: usize = 24;
const VERSION: u32 = 3_007_000;

/// Verifies each complete frame in checksum order and returns bytes read.
/// The caller holds the writer lock, so the uncommitted tail can go.
pub(crate) fn validate(path: &Path) -> Result<u64> {
    let Some(mut file) = open(path, true)? else {
        return Ok(0);
    };
    let extent = Extent::read(path, &mut file)?;
    scan(&mut file, &extent, true)
}

/// Verifies the WAL for a parked reader, whose snapshot is already pinned. It
/// can ignore the uncommitted tail. Only the next exclusive writer may
/// truncate it before appending frames.
pub(crate) fn inspect(path: &Path) -> Result<u64> {
    match open(path, false)? {
        Some(mut file) => settle(&mut file, |file| Extent::read(path, file)),
        None => Ok(0),
    }
}

/// Scans until a scan succeeds, or until two find damage at the same place. A
/// writer can change the file during a scan without touching what the pinned
/// snapshot needs. It can cut or overwrite the frames that a failed commit
/// left after the last one. If the whole snapshot was in the main file when it
/// was pinned, the writer can also empty the WAL and start another. SQLite does
/// not reset that one while the snapshot is pinned, once it holds a commit.
fn settle(file: &mut File, mut look: impl FnMut(&mut File) -> Result<Extent>) -> Result<u64> {
    let mut damaged = None;
    loop {
        let extent = look(file)?;
        match scan(file, &extent, false) {
            Err(Error::WalCorrupt { offset }) if damaged != Some(offset) => damaged = Some(offset),
            Err(Error::Io(error)) if error.kind() == io::ErrorKind::UnexpectedEof => (),
            result => return result,
        }
    }
}

fn open(path: &Path, write: bool) -> Result<Option<File>> {
    let log = OpenOptions::new()
        .read(true)
        .write(write)
        .open(sidecar(path, "-wal"));
    match log {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The header of a WAL, shorter if the file is, the length of the file, and
/// the record of how much of it was synced.
struct Extent {
    synced: Option<Synced>,
    header: Vec<u8>,
    len: u64,
}

impl Extent {
    /// Leaves the file at its first frame.
    fn read(path: &Path, file: &mut File) -> Result<Self> {
        // Read the record first. A concurrent writer can then only extend the
        // WAL past it, or start another with other salts.
        let synced = Synced::read(path)?;
        file.rewind()?;
        let mut header = Vec::with_capacity(HEADER);
        file.by_ref().take(HEADER as u64).read_to_end(&mut header)?;
        let len = file.metadata()?.len();
        Ok(Self {
            synced,
            header,
            len,
        })
    }
}

fn scan(file: &mut File, extent: &Extent, repair: bool) -> Result<u64> {
    let &Extent {
        ref synced,
        ref header,
        len,
    } = extent;
    // A parked reader can find a WAL that a writer has just emptied.
    if len < HEADER as u64 || !repair && header.len() < HEADER {
        if repair && len != 0 {
            file.set_len(0)?;
            file.sync_all()?;
        }
        return Ok(0);
    }
    let error = |offset| Error::WalCorrupt { offset };
    let header: &[u8; HEADER] = header.as_slice().try_into().map_err(|_| error(0))?;
    let synced_end = synced.as_ref().map(|record| record.end(&header[16..24]));
    let mut checksum = Checksum::new(match be(&header[..4]) {
        0 => {
            // The VFS zeroes the magic number to discard a cycle that it never
            // synced. Damage can zero the salts too, and then the frames show
            // which cycle the header began.
            let mut frames = Vec::new();
            file.read_to_end(&mut frames)?;
            if synced_end > Some(HEADER as u64)
                || synced
                    .as_ref()
                    .is_some_and(|record| record.has_frame(&frames))
            {
                return Err(error(0));
            }
            if repair {
                file.set_len(0)?;
                file.sync_all()?;
            }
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
        } else {
            // A writer syncs each commit before it writes the next, so a frame
            // after the damaged commit shows that its sync returned. SQLite can
            // also repeat a commit's last frame to pad a sector, before that
            // sync. It does so only with `psow=0`, which no server connection
            // sets, and such a commit is refused.
            if same_cycle && damaged_commit_ended {
                return Err(error(first));
            }
            damaged_commit_ended |= commit;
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
    words: [u32; 2],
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
    use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};

    use commonfabric_core_ir::{
        bundle::content_hash,
        plan::{ExecutablePlan, Header, LineageId, ProfileHash},
    };

    use super::*;
    use crate::{
        binding::{ParkedRead, SourceBundleRecord, SourcePlan, Work},
        park::{OpenSpace, ParkedSpace, SpaceLifecycle},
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

    /// Installs a plan, with a source of the given size.
    fn install(store: &mut OpenSpace<'_>, source: Option<usize>) {
        let plan = empty_plan();
        let Some(size) = source else {
            store.install_plan(&plan).unwrap();
            return;
        };
        let bytes = vec![b'x'; size];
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
        store
            .install_plans_with_source(&[root], &bundle, None)
            .unwrap();
    }

    fn reopen(with_source: bool) -> Work {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        let store = space.open_writer(0, |_| Ok(())).unwrap();
        install(store, with_source.then_some(MIB));
        drop(space);
        let len = fs::metadata(sidecar(&path, "-wal")).unwrap().len();
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        let work = space.open_space(0, |_| Ok(())).unwrap().take_work();
        assert_eq!(work.wal_validation_bytes, len);
        drop(space);
        let db = rusqlite::Connection::open(&path).unwrap();
        let list: String = db
            .query_row("SELECT group_concat(type||' '||name||' '||rootpage||' '||length(coalesce(sql,'')), '; ') FROM sqlite_schema", [], |r| r.get(0))
            .unwrap();
        let pages: i64 = db.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
        println!("TRACE source {with_source} pages {pages} read {} schema: {list}", work.pages_read);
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

    fn space(dir: &tempfile::TempDir) -> (PathBuf, SpaceLifecycle<'static>) {
        let path = dir.path().join("space.sqlite");
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        space.open_writer(0, |_| Ok(())).unwrap();
        (path, space)
    }

    /// The new WAL has other salts. It is empty, shorter than the old one, or
    /// longer.
    #[test]
    fn a_reader_looks_again_when_the_wal_is_reset_during_its_scan() {
        for commits in [&[][..], &[None], &[None, Some(MIB)]] {
            let dir = tempfile::tempdir().unwrap();
            let (path, mut space) = space(&dir);
            let checkpoint = |mode| {
                let db = rusqlite::Connection::open(&path).unwrap();
                let sql = format!("PRAGMA wal_checkpoint({mode})");
                let busy: i64 = db.query_row(&sql, [], |row| row.get(0)).unwrap();
                assert_eq!(busy, 0, "{mode}");
            };
            checkpoint("PASSIVE");
            // The whole snapshot is in the main file, so it does not keep the
            // WAL from being reset.
            let pinned = ParkedRead::open(&path).unwrap();
            let version = pinned.writer_version().unwrap();

            let mut looks = 0;
            let mut wal = open(&path, false).unwrap().unwrap();
            let result = settle(&mut wal, |file| {
                let extent = Extent::read(&path, file)?;
                looks += 1;
                if looks == 1 {
                    assert!(extent.len > HEADER as u64);
                    checkpoint("TRUNCATE");
                    for &source in commits {
                        install(space.open_writer(0, |_| Ok(())).unwrap(), source);
                    }
                    let len = file.metadata()?.len();
                    assert_eq!(len > extent.len, commits.len() == 2, "{len} bytes");
                }
                Ok(extent)
            });
            result.unwrap_or_else(|error| panic!("{commits:?}: {error}"));
            assert_eq!(looks, 2, "{commits:?}");
            assert_eq!(pinned.writer_version().unwrap(), version);
        }
    }

    /// The changes stand for a commit that overwrites the frames that a failed
    /// one left, and for the next writer, which cuts them.
    #[test]
    fn a_reader_looks_again_when_the_tail_changes_during_its_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (path, space) = space(&dir);
        drop(space);
        let mut writer = open(&path, true).unwrap().unwrap();
        let len = writer.metadata().unwrap().len();
        let frame = (FRAME_HEADER + 4096) as u64;
        let mut wal = open(&path, false).unwrap().unwrap();

        // The first scan finds one frame half written, and the second another.
        let places = [HEADER as u64, len - frame];
        assert_ne!(places[0], places[1]);
        let mut invert = |place| -> Result<()> {
            let mut payload = [0; 8];
            let at = io::SeekFrom::Start(place + FRAME_HEADER as u64);
            writer.seek(at)?;
            writer.read_exact(&mut payload)?;
            writer.seek(at)?;
            Ok(writer.write_all(&payload.map(|byte| !byte))?)
        };
        let mut looks = 0;
        let result = settle(&mut wal, |file| {
            let extent = Extent::read(&path, file)?;
            if looks > 0 {
                invert(places[looks - 1])?;
            }
            if looks < places.len() {
                invert(places[looks])?;
            }
            looks += 1;
            Ok(extent)
        });
        assert_eq!((result.unwrap(), looks), (len, 3));

        writer.set_len(len + frame).unwrap();
        looks = 0;
        let result = settle(&mut wal, |file| {
            let extent = Extent::read(&path, file)?;
            looks += 1;
            writer.set_len(len)?;
            Ok(extent)
        });
        assert_eq!((result.unwrap(), looks), (len, 2));
    }

    #[test]
    fn a_reader_reports_damage_and_leaves_the_tail_of_the_wal() {
        let dir = tempfile::tempdir().unwrap();
        let (path, space) = space(&dir);
        drop(space);
        let mut wal = open(&path, true).unwrap().unwrap();
        let len = wal.metadata().unwrap().len();
        wal.set_len(len + 511).unwrap();
        assert_eq!(inspect(&path).unwrap(), len);
        assert_eq!(wal.metadata().unwrap().len(), len + 511);

        let first = HEADER as u64;
        wal.seek(io::SeekFrom::Start(first + FRAME_HEADER as u64))
            .unwrap();
        wal.write_all(&[0xff; 8]).unwrap();
        let error = inspect(&path).unwrap_err();
        assert!(matches!(error, Error::WalCorrupt { offset } if offset == first));
    }
}
