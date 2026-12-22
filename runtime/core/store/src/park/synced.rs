//! Reads and prepares the record of how much of the WAL has been synced
//! (STORE-62). `probe.c` rewrites it after each commit's sync and syncs it
//! before a checkpoint copies any frame into the database file.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

use crate::binding::Result;

use super::{
    lock::sidecar,
    wal::{Checksum, HEADER},
};

const MAGIC: &[u8; 8] = b"cfsynced";

/// The end of the last commit in one WAL cycle whose sync returned. A cycle
/// is the run of frames that share the salts in the WAL header.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Synced {
    salts: [u8; 8],
    end: u64,
}

impl Synced {
    /// Returns `None` when the record is missing or fails its checksum.
    pub(crate) fn read(database: &Path) -> Option<Self> {
        let bytes: [u8; 32] = fs::read(sidecar(database, "-synced"))
            .ok()?
            .try_into()
            .ok()?;
        (bytes[..8] == *MAGIC && Self::checksum(&bytes).matches(&bytes[24..])).then(|| Self {
            salts: bytes[8..16].try_into().expect("WAL salts"),
            end: u64::from_be_bytes(bytes[16..24].try_into().expect("synced end")),
        })
    }

    /// Returns the synced end of the cycle with these salts. The record can
    /// belong to an earlier cycle, whose frames are all in the database file.
    pub(crate) fn end(&self, salts: &[u8]) -> u64 {
        if self.salts == *salts { self.end } else { 0 }
    }

    fn checksum(bytes: &[u8; 32]) -> Checksum {
        let mut checksum = Checksum::new(true);
        checksum.add(&bytes[..24]);
        checksum
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn encode(&self) -> [u8; 32] {
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..16].copy_from_slice(&self.salts);
        bytes[16..24].copy_from_slice(&self.end.to_be_bytes());
        let [a, b] = Self::checksum(&bytes).words;
        bytes[24..28].copy_from_slice(&a.to_be_bytes());
        bytes[28..].copy_from_slice(&b.to_be_bytes());
        bytes
    }
}

/// Makes the record cover the validated WAL before a writer changes it. The
/// caller holds the space lock.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn prepare(database: &Path) -> Result<()> {
    use std::os::unix::fs::FileExt;

    let recorded = Synced::read(database);
    let current = match File::open(sidecar(database, "-wal")) {
        Ok(mut wal) => {
            let end = wal.metadata()?.len();
            let mut header = [0; HEADER];
            if end > HEADER as u64 {
                wal.read_exact(&mut header)?;
            }
            let salts = header[16..24].try_into().expect("WAL salts");
            let current = Synced { salts, end };
            if end <= HEADER as u64 {
                None
            } else {
                if recorded != Some(current) {
                    // A process that stopped before its sync leaves frames
                    // that validate from the page cache alone.
                    wal.sync_all()?;
                }
                Some(current)
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    // Without frames, any valid record already describes an earlier cycle.
    if recorded.is_some() && (current.is_none() || recorded == current) {
        return Ok(());
    }
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(sidecar(database, "-synced"))?;
    let record = current.unwrap_or(Synced {
        salts: [0; 8],
        end: 0,
    });
    file.write_all_at(&record.encode(), 0)?;
    if recorded.is_none() {
        // Recovery refuses a damaged tail when it finds no valid record, so
        // the file must exist on disk before the first commit can be torn.
        file.set_len(32)?;
        file.sync_all()?;
        let parent = database
            .parent()
            .filter(|path| !path.as_os_str().is_empty());
        File::open(parent.unwrap_or(Path::new(".")))?.sync_all()?;
    }
    Ok(())
}

/// The VFS keeps no record on this platform, so recovery refuses every
/// damaged commit.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn prepare(_: &Path) -> Result<()> {
    Ok(())
}
