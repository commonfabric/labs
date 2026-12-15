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
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::secret::Secret;

/// The version of the file's form.
const VERSION: u32 = 1;

/// How long a change waits for the lock another process holds. A process
/// holds it for one renewal at most, which the bounds of a request end.
const LOCK_WAIT: Duration = Duration::from_secs(60);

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
    #[serde(default)]
    owners: BTreeMap<String, BTreeMap<String, Bound>>,
}

impl Default for Contents {
    fn default() -> Self {
        Self {
            version: VERSION,
            owners: BTreeMap::new(),
        }
    }
}

impl Contents {
    pub(crate) fn get(&self, owner: &str, gateway: &str) -> Option<&Bound> {
        self.owners.get(owner)?.get(gateway)
    }

    pub(crate) fn set(&mut self, owner: &str, gateway: &str, credential: Bound) {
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
    /// The file is not a regular file, or others than its owner may read
    /// or write it.
    Exposed,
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

#[cfg(unix)]
mod owner_only {
    use std::{
        fs::{DirBuilder, Metadata, OpenOptions},
        os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
        path::Path,
    };

    pub(super) fn options(options: &mut OpenOptions) -> Result<(), super::CredentialError> {
        options.mode(0o600);
        Ok(())
    }

    pub(super) fn kept(metadata: &Metadata) -> bool {
        metadata.permissions().mode() & 0o077 == 0
    }

    pub(super) fn create_directory(path: &Path) -> std::io::Result<()> {
        DirBuilder::new().recursive(true).mode(0o700).create(path)
    }
}

#[cfg(not(unix))]
mod owner_only {
    use std::{
        fs::{Metadata, OpenOptions},
        path::Path,
    };

    // This system has no permission that keeps a file to its owner, so no
    // credential file is written on it.
    pub(super) fn options(_: &mut OpenOptions) -> Result<(), super::CredentialError> {
        Err(super::CredentialError::Io(
            "keep it to its owner on this system",
            std::io::ErrorKind::Unsupported,
        ))
    }

    pub(super) fn kept(_: &Metadata) -> bool {
        false
    }

    pub(super) fn create_directory(path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path)
    }
}

/// The lock of a credential file and the contents read under it.
pub(crate) struct Locked<'a> {
    file: &'a CredentialFile,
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

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(suffix);
        self.path.with_file_name(name)
    }

    /// Reads the file. A file that does not exist holds no credential.
    pub(crate) fn read(&self) -> Result<Contents, CredentialError> {
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Contents::default());
            }
            Err(error) => return Err(io_error("read it")(error)),
        };
        if !metadata.is_file() || !owner_only::kept(&metadata) {
            return Err(CredentialError::Exposed);
        }
        let text = fs::read(&self.path).map_err(io_error("read it"))?;
        let contents: Contents =
            serde_json::from_slice(&text).map_err(|_| CredentialError::Malformed)?;
        if contents.version != VERSION {
            return Err(CredentialError::Malformed);
        }
        Ok(contents)
    }

    /// Takes the file's lock and reads the file under it.
    pub(crate) async fn lock(&self) -> Result<Locked<'_>, CredentialError> {
        if let Some(directory) = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            owner_only::create_directory(directory).map_err(io_error("create its directory"))?;
        }
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).write(true);
        owner_only::options(&mut options)?;
        let lock = options
            .open(self.sibling(".lock"))
            .map_err(io_error("open its lock"))?;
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
            contents: self.read()?,
            file: self,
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
        let temporary = self.file.sibling(&format!(".{suffix}.new"));
        let mut text = serde_json::to_vec_pretty(&self.contents)
            .map_err(|_| CredentialError::Io("write it", io::ErrorKind::InvalidData))?;
        text.push(b'\n');
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        owner_only::options(&mut options)?;
        let written = (|| {
            let mut file = options.open(&temporary)?;
            file.write_all(&text)?;
            file.sync_all()?;
            fs::rename(&temporary, &self.file.path)
        })();
        if let Err(error) = written {
            // The new file holds credentials, so it is not left behind.
            let _ = fs::remove_file(&temporary);
            return Err(io_error("write it")(error));
        }
        // The rename lasts through a loss of power once the directory is
        // written. A file system that cannot do this keeps the rename.
        if let Some(directory) = self.file.path.parent()
            && let Ok(directory) = File::open(directory)
        {
            let _ = directory.sync_all();
        }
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
        assert_eq!(mode(&file.sibling(".lock")), 0o600);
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
            format!("{{\"version\":1,\"owners\":{{\"a\":\"{KEY}\"}}}}"),
        )
        .unwrap();
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600)).unwrap();
        let error = file.read().unwrap_err();
        assert_eq!(error, CredentialError::Malformed);
        assert!(!format!("{error} {error:?}").contains(KEY));

        fs::write(file.path(), "{\"version\":2,\"owners\":{}}").unwrap();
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
        assert_eq!(contents, Contents::default());
    }
}
