//! Files named by the digest of their content (AGENT-48), and the modes the
//! store creates its directories and files with (AGENT-37).

use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
};

use harness_records::Digest;

use crate::StoreError;

/// The SHA-256 digest of `bytes`, as its 32 bytes.
pub fn digest_bytes(bytes: &[u8]) -> [u8; 32] {
    Digest::of(bytes).to_bytes()
}

/// The digest of `bytes`: SHA-256, in lowercase hexadecimal.
pub fn digest(bytes: &[u8]) -> Digest {
    Digest::of(bytes)
}

/// The options a file of the store is opened with. On Unix a file they
/// create can be read and written by its owner and by no other user.
pub(crate) fn private_file() -> OpenOptions {
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Creates `directory` and each directory above it that is missing. On
/// Unix each one created can be read, written, and searched by its owner
/// and by no other user.
pub(crate) fn create_private(directory: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory)
}

/// Creates the work root where there is none, and refuses one that is not
/// private to the user the process runs as (AGENT-37).
pub(crate) fn private_directory(root: &Path) -> Result<(), StoreError> {
    create_private(root)?;
    // The root is examined without following a link: a symbolic link as the
    // root would redirect the store to wherever it points.
    if fs::symlink_metadata(root)?.file_type().is_symlink() {
        return Err(StoreError::Exposed(root.into()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(root)?;
        let user = rustix::process::geteuid().as_raw();
        if !is_private(metadata.uid(), metadata.mode(), user) {
            return Err(StoreError::Exposed(root.into()));
        }
    }
    Ok(())
}

/// Whether a directory with the owner `owner` and the mode `mode` is
/// private to the user `user`: the user owns it, and its mode gives the
/// owner's group and every other user no access at all.
#[cfg(unix)]
pub(crate) fn is_private(owner: u32, mode: u32, user: u32) -> bool {
    owner == user && mode & 0o077 == 0
}

/// Makes the entries of `directory` durable. Only Unix opens a directory as
/// a file to sync it; elsewhere a file's own sync is the guarantee.
fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(directory)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

/// Writes `bytes` as `directory/name` and returns when the file is on stable
/// media, where `sync` asks for that: the file, its entry in `directory`,
/// and, where `directory` is new, its entry in its parent. The file appears
/// under its name only when it is complete, and a file that exists is left
/// as it is (AH-ART-2, AH-OBS-1).
pub(crate) fn write(directory: &Path, name: &str, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    let path = directory.join(name);
    if path.exists() {
        return Ok(());
    }
    let created = !directory.exists();
    create_private(directory)?;
    if sync
        && created
        && let Some(parent) = directory.parent()
    {
        sync_directory(parent)?;
    }
    // One thread writes files, so the name of the unfinished file is free.
    let unfinished = directory.join(format!(".{name}.unfinished"));
    let mut file = private_file()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&unfinished)?;
    file.write_all(bytes)?;
    if sync {
        file.sync_all()?;
    }
    drop(file);
    fs::rename(&unfinished, &path)?;
    if sync {
        sync_directory(directory)?;
    }
    Ok(())
}
