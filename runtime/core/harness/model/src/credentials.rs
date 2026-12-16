//! The credential file (RUN-21).
//!
//! Credentials are in one file that only its owner may read. The file is
//! read whole and replaced whole: a change is made under a lock, written to
//! a new file beside it, and renamed over it, so a reader never sees half a
//! file and two processes never renew one sign-in at the same time. No
//! error of this module quotes the file's text.
//!
//! Each credential is stored with the origin it may be sent to. An adapter
//! sends a credential only to that origin, so a configuration that points
//! an entry's name at another address does not get the credential
//! (AGENT-22).

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt,
    fs::{self, File},
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use sha2::{Digest as _, Sha256};

use crate::secret::Secret;

/// The version of the file's form.
const VERSION: u32 = 2;

/// How long a change waits for the lock another process holds. A process
/// holds it for one renewal at most, which the bounds of a request end.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// The start of a digest of `text`, which tells two texts apart.
pub(crate) fn short_digest(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn write_secret<S: Serializer>(secret: &Secret, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(secret.expose())
}

fn read_secret<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Secret, D::Error> {
    String::deserialize(deserializer).map(Secret::new)
}

/// The tokens of a sign-in, as the file holds them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredSignIn {
    /// The origin of the service that issued the tokens and renews them.
    pub(crate) issuer: String,
    #[serde(serialize_with = "write_secret", deserialize_with = "read_secret")]
    pub(crate) access_token: Secret,
    #[serde(serialize_with = "write_secret", deserialize_with = "read_secret")]
    pub(crate) refresh_token: Secret,
    /// When the access token expires, in milliseconds since the epoch.
    pub(crate) expires_at_ms: u64,
    /// The account the tokens belong to, which each request names.
    #[serde(serialize_with = "write_secret", deserialize_with = "read_secret")]
    pub(crate) account: Secret,
    /// Whether the service refused to renew the tokens, so that a person
    /// has to sign in again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) sign_in_again: bool,
}

/// What a credential is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Stored {
    ApiKey {
        #[serde(serialize_with = "write_secret", deserialize_with = "read_secret")]
        key: Secret,
    },
    SignIn(StoredSignIn),
}

/// One credential, with the origin it may be sent to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Bound {
    /// The scheme, host, and port of the gateway the credential is for.
    pub(crate) origin: String,
    #[serde(flatten)]
    pub(crate) stored: Stored,
}

/// The credentials of the file: for each owner, one for each gateway entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Contents {
    version: u32,
    /// Random text of this file alone, from which the marks of its owners
    /// are made. A file that holds a credential has it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    salt: String,
    #[serde(default)]
    owners: BTreeMap<String, BTreeMap<String, Bound>>,
}

impl Default for Contents {
    fn default() -> Self {
        Self {
            version: VERSION,
            salt: String::new(),
            owners: BTreeMap::new(),
        }
    }
}

impl Contents {
    pub(crate) fn get(&self, owner: &str, gateway: &str) -> Option<&Bound> {
        self.owners.get(owner)?.get(gateway)
    }

    /// A mark of `owner` that only a reader of this file can make. A
    /// snapshot keeps it beside the owner's name, so one that was changed to
    /// name another owner does not agree with that owner's mark (RUN-5). It
    /// stays the same when the owner's key is replaced.
    pub(crate) fn mark(&self, owner: &str) -> String {
        short_digest(&format!("{}\n{owner}", self.salt))
    }

    /// Keeps the credential. The first one gives the file its salt.
    pub(crate) fn set(&mut self, owner: &str, gateway: &str, credential: Bound) {
        if self.salt.is_empty() {
            let mut random = [0_u8; 16];
            getrandom::fill(&mut random).expect("the system gives random bytes");
            self.salt = random.iter().map(|byte| format!("{byte:02x}")).collect();
        }
        self.owners
            .entry(owner.to_owned())
            .or_default()
            .insert(gateway.to_owned(), credential);
    }

    pub(crate) fn remove(&mut self, owner: &str, gateway: &str) -> bool {
        let Some(gateways) = self.owners.get_mut(owner) else {
            return false;
        };
        let removed = gateways.remove(gateway).is_some();
        if gateways.is_empty() {
            self.owners.remove(owner);
        }
        removed
    }
}

/// Why the credential file could not be read or changed. The text names
/// the file's path and never anything the file holds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CredentialError {
    /// The file system refused an operation.
    Io(&'static str, io::ErrorKind),
    /// The file is not a regular file of the harness's user, or another
    /// user may read or write it.
    Exposed,
    /// The file's directory is not a directory of the harness's user that
    /// no other user may change.
    OpenDirectory,
    /// The file's text is not a credential file of this version.
    Malformed,
    /// Another process held the lock for longer than a change waits.
    Busy,
}

impl fmt::Display for CredentialError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(action, kind) => write!(formatter, "could not {action} ({kind})"),
            Self::Exposed => formatter.write_str(
                "is not a regular file that only its owner may read and write, so it is not used",
            ),
            Self::OpenDirectory => formatter.write_str(
                "is not in a directory that only its owner may change, or that directory is a \
                 link, so it is not used",
            ),
            Self::Malformed => {
                formatter.write_str("does not hold credentials in the form of this version")
            }
            Self::Busy => formatter.write_str("is locked by another process"),
        }
    }
}

fn io_error(action: &'static str) -> impl Fn(io::Error) -> CredentialError {
    move |error| CredentialError::Io(action, error.kind())
}

/// The credential file at one path.
#[derive(Clone, Debug)]
pub struct CredentialFile {
    path: PathBuf,
}

/// The directory of a credential file, held open. Every file in it is
/// opened, renamed, and removed through this handle, so a directory put in
/// its place later is not used.
#[cfg(unix)]
mod directory {
    use std::{
        ffi::OsStr,
        fs::{DirBuilder, File, Metadata},
        io,
        os::unix::fs::{DirBuilderExt as _, MetadataExt as _},
        path::Path,
    };

    use rustix::{
        fs::{AtFlags, Mode, OFlags},
        io::Errno,
    };

    use super::{CredentialError, io_error};

    pub(super) struct Directory(File);

    /// Whether the user the harness runs as owns a file or a directory.
    fn owned(metadata: &Metadata) -> bool {
        metadata.uid() == rustix::process::geteuid().as_raw()
    }

    /// Whether an open failed because a link, or something other than a
    /// directory, stands at the path.
    fn misplaced(error: Errno) -> bool {
        matches!(error, Errno::LOOP | Errno::NOTDIR | Errno::MLINK)
    }

    impl Directory {
        /// Opens the directory, without following a link at its path, and
        /// checks the directory that was opened: its owner is the user the
        /// harness runs as, and no other user may add, rename, or remove a
        /// file in it.
        pub(super) fn open(path: &Path) -> Result<Self, CredentialError> {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let opened = match rustix::fs::open(path, flags, Mode::empty()) {
                Ok(opened) => File::from(opened),
                Err(error) if misplaced(error) => return Err(CredentialError::OpenDirectory),
                Err(error) => return Err(io_error("open its directory")(error.into())),
            };
            let metadata = opened.metadata().map_err(io_error("read its directory"))?;
            if !owned(&metadata) || metadata.mode() & 0o022 != 0 {
                return Err(CredentialError::OpenDirectory);
            }
            Ok(Self(opened))
        }

        /// Opens the directory, and makes it where there is none.
        pub(super) fn made(path: &Path) -> Result<Self, CredentialError> {
            if std::fs::symlink_metadata(path)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
            {
                DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(path)
                    .map_err(io_error("create its directory"))?;
            }
            Self::open(path)
        }

        /// Opens a file of the directory once, without following a link at
        /// its name, and checks the file that was opened: it is a regular
        /// file, its owner is the user the harness runs as, and no other
        /// user may read or write it.
        fn file(
            &self,
            name: &OsStr,
            flags: OFlags,
            action: &'static str,
        ) -> Result<File, CredentialError> {
            // A pipe at the name would otherwise hold the open until
            // something writes to it.
            let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let opened = match rustix::fs::openat(&self.0, name, flags, Mode::RUSR | Mode::WUSR) {
                Ok(opened) => File::from(opened),
                Err(error) if misplaced(error) => return Err(CredentialError::Exposed),
                Err(error) => return Err(io_error(action)(error.into())),
            };
            let metadata = opened.metadata().map_err(io_error(action))?;
            if !metadata.is_file() || !owned(&metadata) || metadata.mode() & 0o077 != 0 {
                return Err(CredentialError::Exposed);
            }
            Ok(opened)
        }

        pub(super) fn read(&self, name: &OsStr) -> Result<File, CredentialError> {
            self.file(name, OFlags::RDONLY, "read it")
        }

        pub(super) fn lock(&self, name: &OsStr) -> Result<File, CredentialError> {
            self.file(name, OFlags::WRONLY | OFlags::CREATE, "open its lock")
        }

        /// Makes a new file. A file or a link at the name is refused.
        pub(super) fn create(&self, name: &OsStr) -> Result<File, CredentialError> {
            let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
            self.file(name, flags, "write it")
        }

        pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            Ok(rustix::fs::renameat(&self.0, from, &self.0, to)?)
        }

        pub(super) fn remove(&self, name: &OsStr) {
            let _ = rustix::fs::unlinkat(&self.0, name, AtFlags::empty());
        }

        pub(super) fn sync(&self) {
            let _ = self.0.sync_all();
        }
    }
}

// This system has no permission that keeps a file to its owner, so no
// credential file is read or written on it.
#[cfg(not(unix))]
mod directory {
    use std::{ffi::OsStr, fs::File, io, path::Path};

    use super::CredentialError;

    pub(super) enum Directory {}

    impl Directory {
        pub(super) fn open(_: &Path) -> Result<Self, CredentialError> {
            Err(CredentialError::Io(
                "keep it to its owner on this system",
                io::ErrorKind::Unsupported,
            ))
        }

        pub(super) fn made(path: &Path) -> Result<Self, CredentialError> {
            Self::open(path)
        }

        pub(super) fn read(&self, _: &OsStr) -> Result<File, CredentialError> {
            match *self {}
        }

        pub(super) fn lock(&self, _: &OsStr) -> Result<File, CredentialError> {
            match *self {}
        }

        pub(super) fn create(&self, _: &OsStr) -> Result<File, CredentialError> {
            match *self {}
        }

        pub(super) fn rename(&self, _: &OsStr, _: &OsStr) -> io::Result<()> {
            match *self {}
        }

        pub(super) fn remove(&self, _: &OsStr) {
            match *self {}
        }

        pub(super) fn sync(&self) {
            match *self {}
        }
    }
}

use directory::Directory;

/// The lock of a credential file and the contents read under it.
pub(crate) struct Locked<'a> {
    file: &'a CredentialFile,
    directory: Directory,
    pub(crate) contents: Contents,
    // The lock is held until this is dropped.
    _lock: File,
}

impl CredentialFile {
    /// The credential file at `path`. Nothing is read or created until a
    /// credential is looked up or stored.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn directory(&self) -> &Path {
        match self.path.parent() {
            Some(directory) if !directory.as_os_str().is_empty() => directory,
            _ => Path::new("."),
        }
    }

    /// The name of the file, with `suffix` after it.
    fn name(&self, suffix: &str) -> OsString {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(suffix);
        name
    }

    /// Reads the file. A file or a directory that does not exist holds no
    /// credential.
    ///
    /// On a system other than Unix this always fails, whether or not the
    /// file exists: the harness cannot check there who may read it. It is
    /// called only for a gateway whose credential is in the file, so a
    /// gateway with a key from a variable or with none works there.
    pub(crate) fn read(&self) -> Result<Contents, CredentialError> {
        match Directory::open(self.directory()) {
            Ok(directory) => self.read_in(&directory),
            Err(CredentialError::Io(_, io::ErrorKind::NotFound)) => Ok(Contents::default()),
            Err(error) => Err(error),
        }
    }

    fn read_in(&self, directory: &Directory) -> Result<Contents, CredentialError> {
        let mut file = match directory.read(&self.name("")) {
            Ok(file) => file,
            Err(CredentialError::Io(_, io::ErrorKind::NotFound)) => {
                return Ok(Contents::default());
            }
            Err(error) => return Err(error),
        };
        let mut text = Vec::new();
        file.read_to_end(&mut text).map_err(io_error("read it"))?;
        let contents: Contents =
            serde_json::from_slice(&text).map_err(|_| CredentialError::Malformed)?;
        let unsalted = contents.salt.is_empty() && !contents.owners.is_empty();
        if contents.version != VERSION || unsalted {
            return Err(CredentialError::Malformed);
        }
        Ok(contents)
    }

    /// Takes the file's lock and reads the file under it.
    pub(crate) async fn lock(&self) -> Result<Locked<'_>, CredentialError> {
        let directory = Directory::made(self.directory())?;
        let lock = directory.lock(&self.name(".lock"))?;
        let waited = tokio::time::Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) if waited.elapsed() < LOCK_WAIT => {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(fs::TryLockError::WouldBlock) => return Err(CredentialError::Busy),
                Err(fs::TryLockError::Error(error)) => {
                    return Err(io_error("take its lock")(error));
                }
            }
        }
        Ok(Locked {
            contents: self.read_in(&directory)?,
            file: self,
            directory,
            _lock: lock,
        })
    }
}

impl Locked<'_> {
    /// Replaces the file with the contents.
    pub(crate) fn write(&self) -> Result<(), CredentialError> {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random)
            .map_err(|_| CredentialError::Io("name a new file", io::ErrorKind::Other))?;
        let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let temporary = self.file.name(&format!(".{suffix}.new"));
        let mut text = serde_json::to_vec_pretty(&self.contents)
            .map_err(|_| CredentialError::Io("write it", io::ErrorKind::InvalidData))?;
        text.push(b'\n');
        let mut file = self.directory.create(&temporary)?;
        let written = (|| {
            file.write_all(&text)?;
            file.sync_all()?;
            self.directory.rename(&temporary, &self.file.name(""))
        })();
        if let Err(error) = written {
            // The new file holds credentials, so it is not left behind.
            self.directory.remove(&temporary);
            return Err(io_error("write it")(error));
        }
        // The rename lasts through a loss of power once the directory is
        // written. A file system that cannot do this keeps the rename.
        self.directory.sync();
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    const KEY: &str = "sk-made-up-credential-file-key";

    fn key() -> Bound {
        Bound {
            origin: "https://gateway.example".into(),
            stored: Stored::ApiKey {
                key: Secret::new(KEY),
            },
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[tokio::test]
    async fn a_credential_is_written_to_a_file_only_its_owner_may_read() {
        let home = tempfile::tempdir().unwrap();
        let file = CredentialFile::new(home.path().join("state/credentials.json"));
        assert_eq!(file.read().unwrap().get("alice", "main"), None);

        let mut locked = file.lock().await.unwrap();
        locked.contents.set("alice", "main", key());
        locked.write().unwrap();
        drop(locked);

        assert_eq!(mode(file.path()), 0o600);
        assert_eq!(mode(file.path().parent().unwrap()), 0o700);
        assert_eq!(mode(&file.path().with_file_name(file.name(".lock"))), 0o600);
        assert_eq!(file.read().unwrap().get("alice", "main"), Some(&key()));
        assert_eq!(file.read().unwrap().get("bob", "main"), None);
        let names: Vec<_> = fs::read_dir(file.path().parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    #[tokio::test]
    async fn a_file_that_others_may_read_is_not_used() {
        let home = tempfile::tempdir().unwrap();
        let file = CredentialFile::new(home.path().join("credentials.json"));
        let mut locked = file.lock().await.unwrap();
        locked.contents.set("alice", "main", key());
        locked.write().unwrap();
        drop(locked);
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(file.read(), Err(CredentialError::Exposed));
        assert_eq!(file.lock().await.err(), Some(CredentialError::Exposed));
    }

    #[tokio::test]
    async fn a_link_in_the_files_place_is_not_followed() {
        let home = tempfile::tempdir().unwrap();
        let real = CredentialFile::new(home.path().join("real.json"));
        let mut locked = real.lock().await.unwrap();
        locked.contents.set("alice", "main", key());
        locked.write().unwrap();
        drop(locked);
        let linked = home.path().join("credentials.json");
        std::os::unix::fs::symlink(real.path(), &linked).unwrap();
        assert_eq!(
            CredentialFile::new(linked).read(),
            Err(CredentialError::Exposed)
        );
    }

    #[tokio::test]
    async fn an_error_never_quotes_the_files_text() {
        let home = tempfile::tempdir().unwrap();
        let file = CredentialFile::new(home.path().join("credentials.json"));
        fs::write(
            file.path(),
            format!("{{\"version\":2,\"owners\":{{\"a\":\"{KEY}\"}}}}"),
        )
        .unwrap();
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600)).unwrap();
        let error = file.read().unwrap_err();
        assert_eq!(error, CredentialError::Malformed);
        assert!(!format!("{error} {error:?}").contains(KEY));

        fs::write(file.path(), "{\"version\":1,\"owners\":{}}").unwrap();
        assert_eq!(file.read(), Err(CredentialError::Malformed));
    }

    #[tokio::test]
    async fn a_stored_credential_shows_no_secret_when_debugged() {
        let sign_in = Bound {
            origin: "https://codex.example".into(),
            stored: Stored::SignIn(StoredSignIn {
                issuer: "https://sign-in.example".into(),
                access_token: Secret::new("made-up-access"),
                refresh_token: Secret::new("made-up-refresh"),
                expires_at_ms: 1,
                account: Secret::new("made-up-account"),
                sign_in_again: false,
            }),
        };
        let shown = format!("{sign_in:?} {:?}", key());
        for secret in ["made-up-access", "made-up-refresh", "made-up-account", KEY] {
            assert!(!shown.contains(secret), "{shown}");
        }
        let written = serde_json::to_string(&sign_in).unwrap();
        assert!(written.contains("made-up-refresh"));
        assert_eq!(serde_json::from_str::<Bound>(&written).unwrap(), sign_in);
    }

    #[tokio::test]
    async fn a_second_change_waits_for_the_first_to_end() {
        let home = tempfile::tempdir().unwrap();
        let file = CredentialFile::new(home.path().join("credentials.json"));
        let mut first = file.lock().await.unwrap();
        let other = file.clone();
        let second = tokio::spawn(async move {
            let mut locked = other.lock().await.unwrap();
            let seen = locked.contents.get("alice", "main").cloned();
            locked.contents.set("bob", "main", key());
            locked.write().unwrap();
            seen
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!second.is_finished());
        first.contents.set("alice", "main", key());
        first.write().unwrap();
        drop(first);
        // The second change read the file after the first wrote it.
        assert_eq!(second.await.unwrap(), Some(key()));
        let contents = file.read().unwrap();
        assert!(contents.get("alice", "main").is_some());
        assert!(contents.get("bob", "main").is_some());
    }

    #[tokio::test]
    async fn removing_the_last_credential_of_an_owner_removes_the_owner() {
        let mut contents = Contents::default();
        contents.set("alice", "main", key());
        assert!(contents.remove("alice", "main"));
        assert!(!contents.remove("alice", "main"));
        assert!(contents.owners.is_empty());
    }

    async fn stored(file: &CredentialFile) {
        let mut locked = file.lock().await.unwrap();
        locked.contents.set("alice", "main", key());
        locked.write().unwrap();
    }

    #[tokio::test]
    async fn a_directory_others_may_change_or_a_link_to_one_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let real = home.path().join("real");
        let file = CredentialFile::new(real.join("credentials.json"));
        stored(&file).await;
        for mode in [0o770, 0o702, 0o777] {
            fs::set_permissions(&real, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(file.read().unwrap_err(), CredentialError::OpenDirectory);
            assert_eq!(
                file.lock().await.err(),
                Some(CredentialError::OpenDirectory),
                "{mode:o}"
            );
        }
        // Others may read the directory: the file in it is its owner's.
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(file.read().is_ok());

        let linked = home.path().join("linked");
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        let through = CredentialFile::new(linked.join("credentials.json"));
        assert_eq!(through.read().unwrap_err(), CredentialError::OpenDirectory);
        assert_eq!(
            through.lock().await.err(),
            Some(CredentialError::OpenDirectory)
        );
    }

    #[tokio::test]
    async fn a_lock_that_is_a_link_or_that_others_may_open_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let file = CredentialFile::new(home.path().join("credentials.json"));
        let lock = home.path().join("credentials.json.lock");
        let other = home.path().join("other");
        fs::write(&other, "kept").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&other, &lock).unwrap();
        assert_eq!(file.lock().await.err(), Some(CredentialError::Exposed));
        fs::remove_file(&lock).unwrap();
        // A link to a file that is not there makes no file.
        let absent = home.path().join("absent");
        std::os::unix::fs::symlink(&absent, &lock).unwrap();
        assert_eq!(file.lock().await.err(), Some(CredentialError::Exposed));
        assert!(!absent.exists());
        fs::remove_file(&lock).unwrap();

        stored(&file).await;
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(file.lock().await.err(), Some(CredentialError::Exposed));
    }

    #[tokio::test]
    async fn a_directory_put_in_the_place_of_the_locked_one_gets_no_credential() {
        let home = tempfile::tempdir().unwrap();
        let (real, moved) = (home.path().join("real"), home.path().join("moved"));
        let file = CredentialFile::new(real.join("credentials.json"));
        stored(&file).await;
        let mut locked = file.lock().await.unwrap();
        fs::rename(&real, &moved).unwrap();
        fs::create_dir(&real).unwrap();
        locked.contents.set("bob", "main", key());
        locked.write().unwrap();
        assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
        let written = CredentialFile::new(moved.join("credentials.json"));
        assert_eq!(written.read().unwrap().get("bob", "main"), Some(&key()));
    }

    #[test]
    fn a_pipe_in_the_place_of_the_file_is_refused_and_not_waited_on() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("credentials.json");
        let made = std::process::Command::new("mkfifo")
            .args(["-m", "600"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(
            CredentialFile::new(path).read().unwrap_err(),
            CredentialError::Exposed
        );
    }
}
