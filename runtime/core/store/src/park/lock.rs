//! Holds the writer lock across validation, SQLite recovery, and close.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use crate::binding::{Error, Result};

pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Releases the advisory lock even across a fork racing with close.
pub(crate) struct SpaceLock(File);

impl Drop for SpaceLock {
    fn drop(&mut self) {
        // A fork can briefly hold a duplicate descriptor until exec closes it.
        let _ = self.0.unlock();
    }
}

/// Returns the canonical database path and its exclusive advisory lock.
pub(crate) fn acquire(path: &Path) -> Result<(PathBuf, SpaceLock)> {
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let name = path
                .file_name()
                .ok_or(Error::Format("Missing space file name"))?;
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
            let path = parent.unwrap_or(Path::new(".")).canonicalize()?.join(name);
            // A dangling symlink could otherwise name a different lock from
            // its target after SQLite creates the database.
            if fs::symlink_metadata(&path).is_ok() {
                return Err(error.into());
            }
            path
        }
        Err(error) => return Err(error.into()),
    };
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sidecar(&path, "-lock"))?;
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => Error::SpaceLocked,
        TryLockError::Error(error) => error.into(),
    })?;
    // A stable lock inode allows the next process to acquire the same lock.
    Ok((path, SpaceLock(lock)))
}
