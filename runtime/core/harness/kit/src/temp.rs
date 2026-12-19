//! A directory for one run of a scenario or one test, removed when dropped.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A directory that only its owner may read, removed with everything in it
/// when the value is dropped.
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates a directory under the system's directory for temporary files,
    /// with `label` in its name.
    pub fn new(label: &str) -> io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.subsec_nanos())
            .unwrap_or_default();
        // A Unix socket's path is short, and so is the directory's name.
        let name = format!(
            "hk-{label}-{}-{}-{nanos:x}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        );
        // A Unix socket's path is short, so the root is the shortest one the
        // system gives. The root's links are resolved before the directory
        // is made, and the directory is made and never looked up again, so
        // the path this value removes is the one it created.
        let root = fs::canonicalize(env::temp_dir())?;
        let path = root.join(name);
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path })
    }

    /// Removes everything in the directory and leaves the directory.
    pub fn empty(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            // A link is removed as a link, and nothing it names is touched.
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// The directory's path, with every link resolved.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // A directory that cannot be removed is left for the system to clear.
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_is_private_emptied_and_removed() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TempDir::new("temp").unwrap();
        let path = directory.path().to_owned();
        assert_eq!(path, fs::canonicalize(&path).unwrap());
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        fs::create_dir(path.join("inner")).unwrap();
        fs::write(path.join("inner/file"), "x").unwrap();
        fs::write(path.join("file"), "x").unwrap();
        directory.empty().unwrap();
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        drop(directory);
        assert!(!path.exists());
    }
}
