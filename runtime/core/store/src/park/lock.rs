//! Holds the writer lock across validation, SQLite recovery, and close.

use std::{
    fs::{self, File, OpenOptions},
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
        let _ = advisory(&self.0, false, false);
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
        .open(&path)?;
    advisory(&lock, true, true)?;
    Ok((path, SpaceLock(lock)))
}

// SQLite uses byte ranges starting at 1 GiB. An open-file-description lock
// on byte zero survives closes of independent SQLite connections.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[allow(unsafe_code)]
fn advisory(file: &File, acquire: bool, exclusive: bool) -> Result<()> {
    use std::os::fd::AsRawFd;
    let range = libc::flock {
        l_type: if acquire && !exclusive {
            libc::F_RDLCK
        } else if acquire {
            libc::F_WRLCK
        } else {
            libc::F_UNLCK
        } as _,
        l_whence: libc::SEEK_SET as _,
        l_start: 0,
        l_len: 1,
        l_pid: 0,
    };
    // The descriptor and initialized range remain live for this call.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &range) } == -1 {
        let error = io::Error::last_os_error();
        if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)) {
            return Err(Error::SpaceLocked);
        }
        return Err(error.into());
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn advisory(file: &File, acquire: bool, exclusive: bool) -> Result<()> {
    if !acquire {
        return Ok(file.unlock()?);
    }
    (if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    })
    .map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => Error::SpaceLocked,
        std::fs::TryLockError::Error(error) => error.into(),
    })
}

pub(crate) fn shared(path: &Path) -> Result<SpaceLock> {
    let file = File::open(path)?;
    advisory(&file, true, false)?;
    Ok(SpaceLock(file))
}
