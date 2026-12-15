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
        let name = format!(
            "harness-kit-{label}-{}-{}-{nanos}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        );
        // A Unix socket's path is short, so the root is the shortest one the
        // system gives.
        let root = env::temp_dir();
        let path = root.join(name);
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self {
            path: fs::canonicalize(path)?,
        })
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
