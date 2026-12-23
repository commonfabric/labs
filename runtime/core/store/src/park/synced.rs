//! Reads and prepares the record of how much of the WAL has been synced
//! (STORE-62). `probe.c` rewrites it after each commit's sync and syncs it
//! before a checkpoint copies any frame into the database file.

use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use crate::binding::{Result, probe};

use super::{lock::sidecar, wal::HEADER};

/// The end of the last commit in one WAL cycle whose sync returned. A cycle
/// is the run of frames that share the salts in the WAL header.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Synced {
    salts: [u8; 8],
    end: u64,
}

impl Synced {
    /// Returns `None` when the record is missing, has another length, or fails
    /// its checksum.
    pub(crate) fn read(database: &Path) -> Result<Option<Self>> {
        let mut bytes = Vec::with_capacity(33);
        match File::open(sidecar(database, "-synced")) {
            Ok(file) => file.take(33).read_to_end(&mut bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let Ok(bytes) = <[u8; 32]>::try_from(bytes) else {
            return Ok(None);
        };
        let record = Self {
            salts: bytes[8..16].try_into().expect("WAL salts"),
            end: u64::from_be_bytes(bytes[16..24].try_into().expect("synced end")),
        };
        Ok((record.encode() == bytes).then_some(record))
    }

    /// Whether these bytes hold a frame of a cycle with a synced commit.
    pub(crate) fn has_frame(&self, bytes: &[u8]) -> bool {
        self.end > HEADER as u64 && bytes.windows(8).any(|salts| salts == self.salts)
    }

    /// Returns the synced end of the cycle with these salts. The record can
    /// belong to an earlier cycle, whose frames are all in the database file.
    pub(crate) fn end(&self, salts: &[u8]) -> u64 {
        if self.salts == *salts { self.end } else { 0 }
    }

    fn encode(&self) -> [u8; 32] {
        probe::encode_synced(&self.salts, self.end)
    }
}

/// Makes the record cover the validated WAL before a writer changes it. The
/// caller holds the space lock.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn prepare(database: &Path) -> Result<()> {
    use std::os::unix::fs::FileExt;

    let recorded = Synced::read(database)?;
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
