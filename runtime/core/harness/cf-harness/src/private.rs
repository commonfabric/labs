//! Files and directories that bear authority: the harness's home, its store,
//! its socket, and the files in them belong to the user the harness runs
//! as, and the harness refuses to start where another user could read or
//! change them (AGENT-37, RUN-12, RUN-21).

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// What another user may be allowed to do with a file that bears authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exposure {
    /// Nothing: the file holds a secret.
    None,
    /// Read it: the file says who has authority and holds no secret.
    Read,
}

impl Exposure {
    /// The bits of a mode that the file may not have.
    fn forbidden(self) -> u32 {
        match self {
            Self::None => 0o077,
            Self::Read => 0o022,
        }
    }
}

fn owned(metadata: &fs::Metadata) -> bool {
    metadata.uid() == rustix::process::geteuid().as_raw()
}

/// Creates `path`, with each directory above it that is missing, where it
/// does not exist, and refuses one that is a link, that another user owns,
/// or that another user can read, change, or search.
pub fn directory(path: &Path) -> Result<(), String> {
    let shown = path.display();
    if fs::symlink_metadata(path).is_err() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|error| format!("The directory {shown} cannot be created: {error}."))?;
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("The directory {shown} cannot be read: {error}."))?;
    if !metadata.is_dir() {
        return Err(format!("{shown} is not a directory."));
    }
    if !owned(&metadata) || metadata.mode() & Exposure::None.forbidden() != 0 {
        return Err(format!(
            "The directory {shown} is not private to the user the harness runs as. Its owner has \
             to be that user, and its mode 0700."
        ));
    }
    Ok(())
}

/// Reads the file at `path`, which is not a link, belongs to the user the
/// harness runs as, and exposes no more than `exposure` to another user.
/// `None` where there is no such file.
pub fn read(path: &Path, exposure: Exposure) -> Result<Option<Vec<u8>>, String> {
    let shown = path.display();
    // The file is opened without following a link and without waiting on a
    // pipe, and what is tested is what was opened.
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("The file {shown} cannot be opened: {error}.")),
    };
    let unreadable = |error| format!("The file {shown} cannot be read: {error}.");
    let metadata = file.metadata().map_err(unreadable)?;
    if !metadata.is_file() {
        return Err(format!("{shown} is not a file."));
    }
    if !owned(&metadata) || metadata.mode() & exposure.forbidden() != 0 {
        return Err(match exposure {
            Exposure::None => format!(
                "The file {shown} is not private to the user the harness runs as. Its owner has \
                 to be that user, and its mode 0600."
            ),
            Exposure::Read => {
                format!("The file {shown} can be changed by a user other than the harness's.")
            }
        });
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(unreadable)?;
    Ok(Some(bytes))
}

/// Writes `bytes` as the file at `path`, which only its owner may read. The
/// file appears under its name when it is complete and durable, and replaces
/// one that is there.
pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    place(path, bytes, |unfinished| fs::rename(unfinished, path))
}

/// A file that `create` made.
#[derive(Debug)]
pub struct Created {
    path: PathBuf,
    /// Held open so that no later file can have the same inode number.
    file: File,
}

impl Created {
    /// Removes the file, and leaves another that has its name by now.
    /// `problem` is why, and is returned with what went wrong here added.
    pub fn undo(self, problem: String) -> String {
        let removed = (|| {
            let made = self.file.metadata()?;
            let there = fs::symlink_metadata(&self.path)?;
            if (made.dev(), made.ino()) == (there.dev(), there.ino()) {
                fs::remove_file(&self.path)?;
            }
            Ok::<_, std::io::Error>(())
        })();
        match removed {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => format!(
                "{problem} The file {} was written and cannot be removed: {error}.",
                self.path.display()
            ),
            _ => problem,
        }
    }
}

/// Writes `bytes` as `write` does, and fails where anything has the name
/// `path` already. A failure leaves no file that this call made.
pub fn create(path: &Path, bytes: &[u8]) -> Result<Created, String> {
    let mut created = None;
    let placed = place(path, bytes, |unfinished| {
        let file = File::open(unfinished)?;
        // Unlike a rename, a new link never replaces what has the name.
        fs::hard_link(unfinished, path)?;
        created = Some(Created {
            path: path.into(),
            file,
        });
        fs::remove_file(unfinished)
    });
    match (placed, created) {
        (Ok(()), Some(created)) => Ok(created),
        (Err(problem), Some(created)) => Err(created.undo(problem)),
        (Err(problem), None) => Err(problem),
        (Ok(()), None) => unreachable!("a file that was placed was linked"),
    }
}

/// Writes `bytes` to a new file beside `path`, which `name` then gives the
/// name `path`.
fn place(
    path: &Path,
    bytes: &[u8],
    name: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let failed =
        |error: std::io::Error| format!("The file {} cannot be written: {error}.", path.display());
    let mut beside = path.file_name().unwrap_or_default().to_owned();
    beside.push(format!(".{}.unfinished", random_hexadecimal::<8>()?));
    let unfinished = path.with_file_name(beside);
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&unfinished)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        name(&unfinished)?;
        // The parent of a bare name is an empty path.
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        File::open(directory)?.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(&unfinished);
    }
    written.map_err(failed)
}

/// `BYTES` bytes of the system's random source, in lowercase hexadecimal.
pub fn random_hexadecimal<const BYTES: usize>() -> Result<String, String> {
    let mut bytes = [0; BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("The system's random source failed: {error}."))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use harness_kit::temp::TempDir;

    use super::*;

    #[test]
    fn a_file_with_a_bare_name_is_written_in_the_working_directory() {
        let name = format!("harness-private-{}", std::process::id());
        let written = write(Path::new(&name), b"held");
        let held = fs::read(&name);
        let _ = fs::remove_file(&name);
        written.unwrap();
        assert_eq!(held.unwrap(), b"held");
    }

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_directory_is_created_private_and_one_that_is_exposed_is_refused() {
        let root = TempDir::new("private").unwrap();
        let path = root.path().join("a/b");
        directory(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
        for exposed in [0o750, 0o701, 0o777] {
            mode(&path, exposed);
            assert!(directory(&path).unwrap_err().contains("not private"));
        }
        mode(&path, 0o700);
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(directory(&link).unwrap_err().contains("not a directory"));
    }

    #[test]
    fn a_file_is_read_only_where_no_other_user_has_more_than_its_exposure() {
        let root = TempDir::new("private").unwrap();
        let path = root.path().join("file");
        assert_eq!(read(&path, Exposure::None), Ok(None));
        write(&path, b"held").unwrap();
        assert_eq!(read(&path, Exposure::None), Ok(Some(b"held".to_vec())));
        mode(&path, 0o644);
        assert!(read(&path, Exposure::None).is_err());
        assert!(read(&path, Exposure::Read).is_ok());
        mode(&path, 0o664);
        assert!(read(&path, Exposure::Read).is_err());
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read(&link, Exposure::Read).is_err());
        assert!(read(root.path(), Exposure::Read).is_err());
    }

    #[test]
    fn a_file_that_is_written_replaces_the_one_before_and_leaves_no_other() {
        let root = TempDir::new("private").unwrap();
        let path = root.path().join("file");
        write(&path, b"one").unwrap();
        write(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_is_created_replaces_nothing_and_leaves_no_other() {
        let root = TempDir::new("private").unwrap();
        let path = root.path().join("file");
        create(&path, b"one").unwrap();
        assert!(create(&path, b"two").is_err());
        assert_eq!(read(&path, Exposure::None), Ok(Some(b"one".to_vec())));
        let link = root.path().join("link");
        std::os::unix::fs::symlink(root.path().join("nowhere"), &link).unwrap();
        assert!(create(&link, b"two").is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_creation_that_fails_after_the_file_has_its_name_leaves_no_file() {
        let root = TempDir::new("private").unwrap();
        let path = root.path().join("file");
        // A file can be linked in a directory that cannot be read, and the
        // directory cannot be opened to make the link durable.
        mode(root.path(), 0o300);
        let created = create(&path, b"one");
        mode(root.path(), 0o700);
        assert!(created.unwrap_err().contains("cannot be written"));
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn undoing_a_creation_removes_that_file_and_no_other() {
        let root = TempDir::new("private").unwrap();
        let path = root.path().join("file");
        let created = create(&path, b"one").unwrap();
        assert_eq!(created.undo("Why.".into()), "Why.");
        assert!(!path.exists());
        let created = create(&path, b"one").unwrap();
        write(&path, b"another").unwrap();
        assert_eq!(created.undo("Why.".into()), "Why.");
        assert_eq!(fs::read(&path).unwrap(), b"another");
    }
}
