//! The Unix socket `serve` listens on, and the secrets beside it (RUN-12).
//!
//! The harness makes a secret for each entry of the configuration's
//! `connections.socket` and writes each to a file of its own beside the
//! socket. The configuration holds none of them. The secret a connection
//! presents says which entry it has.
//!
//! One more secret is the command `cf-harness run`'s own. The command is
//! started by the user who owns the home and can read everything in it, so
//! it is trusted as the process that starts the harness is (RUN-26), and a
//! caller that was given the secret of an entry alone is not.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Seek, Write},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use harness_records::Digest;
use tokio::{
    net::{UnixListener, UnixStream},
    sync::Semaphore,
    task::JoinSet,
};

#[cfg(feature = "faults")]
use crate::faults::Faults;
use crate::{
    configuration::{Configuration, EntryName, SocketEntry},
    connection::{self, Access, Admission},
    private::{self, Exposure},
    service::{Grant, Service},
};

/// How many connections are served at a time. One more waits until another
/// ends.
pub const CONNECTIONS: usize = 128;

/// The wait after an accept that failed for want of something of the
/// system's, such as a free descriptor.
pub(crate) const ACCEPT_AGAIN: Duration = Duration::from_millis(100);

/// The file beside the socket at `socket` that holds the secret of the entry
/// `entry`.
pub fn secret_file(socket: &Path, entry: &EntryName) -> PathBuf {
    beside(socket, &format!(".{}.secret", entry.as_str()))
}

/// The file beside the socket at `socket` that holds the secret of the
/// command `run`. No entry's file has the name, since each holds its entry's.
fn run_file(socket: &Path) -> PathBuf {
    beside(socket, ".secret")
}

/// The file whose lock the process that listens at `socket` holds. It names
/// the socket that process bound, and stays when the process ends. So where
/// nobody holds the lock, the socket it names was left by a process that is
/// gone, and any other socket at the path is not the harness's.
fn lock_file(socket: &Path) -> PathBuf {
    beside(socket, ".lock")
}

/// What tells one socket from another that had or will have its path.
fn identity(socket: &fs::Metadata) -> String {
    format!(
        "{}:{}:{}.{}",
        socket.dev(),
        socket.ino(),
        socket.mtime(),
        socket.mtime_nsec()
    )
}

fn beside(socket: &Path, suffix: &str) -> PathBuf {
    let mut name = socket.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    socket.with_file_name(name)
}

/// The entries of the socket: those the configuration states, or the one
/// that states nothing.
fn entries(configuration: &Configuration) -> BTreeMap<EntryName, SocketEntry> {
    let stated = &configuration.connections.socket;
    if stated.is_empty() {
        BTreeMap::from([(EntryName::default_entry(), SocketEntry::default())])
    } else {
        stated.clone()
    }
}

/// A socket that is bound, with the secrets of its entries. Its files are
/// removed when it is dropped.
pub struct Socket {
    listener: UnixListener,
    files: Vec<PathBuf>,
    admits: Arc<[(Digest, Grant)]>,
    entries: Admission,
    /// Held until the files are gone.
    lock: File,
}

impl Drop for Socket {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
    }
}

impl Socket {
    /// Binds the socket at `path` and writes a new secret beside it for each
    /// entry of `configuration`, and one for `run`. The directory that holds
    /// them is private to the harness's user, so no other user reaches the socket at any moment, and a socket another
    /// harness listens on is refused.
    pub async fn bind(path: &Path, configuration: &Configuration) -> Result<Self, String> {
        let shown = path.display();
        let directory = path
            .parent()
            .ok_or_else(|| format!("{shown} is not the path of a socket."))?;
        private::directory(directory)?;
        // The process that listens holds the lock, so whoever has it may
        // replace what a process that ended left. A probe of the socket does
        // not tell the two apart: one with a full backlog refuses it too.
        let lock_path = lock_file(path);
        let mut lock = OpenOptions::new()
            .read(true)
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&lock_path)
            .map_err(|error| format!("{} cannot be opened: {error}.", lock_path.display()))?;
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => format!("Another process listens on {shown}."),
            fs::TryLockError::Error(error) => {
                format!("{} cannot be locked: {error}.", lock_path.display())
            }
        })?;
        let unreadable = |error| format!("{} cannot be used: {error}.", lock_path.display());
        let mut left = String::new();
        lock.read_to_string(&mut left).map_err(unreadable)?;
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{shown} cannot be read: {error}.")),
            Ok(metadata) if !metadata.file_type().is_socket() => {
                return Err(format!("{shown} exists and is not a socket."));
            }
            Ok(metadata) if identity(&metadata) != left => {
                return Err(format!(
                    "{shown} exists, and no harness made it. Remove it if the process that did \
                     has ended."
                ));
            }
            Ok(_) => {
                fs::remove_file(path)
                    .map_err(|error| format!("{shown} cannot be removed: {error}."))?;
            }
        }
        let listener = UnixListener::bind(path)
            .map_err(|error| format!("{shown} cannot be bound: {error}."))?;
        let mut socket = Self {
            listener,
            files: vec![path.to_owned()],
            admits: Arc::new([]),
            entries: Admission::Secret(Arc::new([])),
            lock,
        };
        let bound = fs::symlink_metadata(path).map_err(unreadable)?;
        let lock = &mut socket.lock;
        lock.set_len(0)
            .and_then(|()| lock.rewind())
            .and_then(|()| lock.write_all(identity(&bound).as_bytes()))
            .and_then(|()| lock.sync_all())
            .map_err(unreadable)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("The mode of {shown} cannot be set: {error}."))?;
        let mut admits = Vec::new();
        let admitted = entries(configuration)
            .into_iter()
            .map(|(name, entry)| (secret_file(path, &name), Grant::socket(&entry)));
        for (file, grant) in admitted {
            let secret = private::random_hexadecimal::<32>()?;
            private::write(&file, secret.as_bytes())?;
            socket.files.push(file);
            admits.push((Digest::of(secret.as_bytes()), grant));
        }
        socket.entries = Admission::Secret(admits.clone().into());
        let file = run_file(path);
        let secret = private::random_hexadecimal::<32>()?;
        private::write(&file, secret.as_bytes())?;
        socket.files.push(file);
        admits.push((
            Digest::of(secret.as_bytes()),
            Grant::operator(configuration),
        ));
        socket.admits = admits.into();
        Ok(socket)
    }

    /// Only configured entries may connect from a page. The operator
    /// secret of `run` belongs to the Unix socket alone.
    pub(crate) fn console_admission(&self) -> Admission {
        self.entries.clone()
    }

    /// Serves connections until the returned future is dropped.
    pub async fn serve(&self, service: Arc<Service>, #[cfg(feature = "faults")] faults: Faults) {
        let free = Arc::new(Semaphore::new(CONNECTIONS));
        let mut connections = JoinSet::new();
        loop {
            let Ok(place) = free.clone().acquire_owned().await else {
                return;
            };
            while connections.try_join_next().is_some() {}
            let stream = match self.listener.accept().await {
                Ok((stream, _)) => stream,
                Err(error) => {
                    eprintln!("cf-harness: a connection could not be accepted: {error}");
                    tokio::time::sleep(ACCEPT_AGAIN).await;
                    continue;
                }
            };
            // The mode of the socket and of its directory keep other users
            // out, and the system says who connected.
            let user = rustix::process::geteuid().as_raw();
            if !stream.peer_cred().is_ok_and(|peer| peer.uid() == user) {
                continue;
            }
            let access = Access {
                admission: Admission::Secret(self.admits.clone()),
                #[cfg(feature = "faults")]
                faults,
            };
            let service = service.clone();
            connections.spawn(async move {
                let (reader, writer) = stream.into_split();
                connection::serve(service, reader, writer, access).await;
                drop(place);
            });
        }
    }
}

/// Connects to the harness that listens at `path` for the command `run`, and
/// returns the stream with the secret its first request presents. `None`
/// where no process listens there.
pub(crate) async fn connect(path: &Path) -> Result<Option<(UnixStream, String)>, String> {
    let Ok(stream) = UnixStream::connect(path).await else {
        return Ok(None);
    };
    let file = run_file(path);
    let secret = private::read(&file, Exposure::None)?
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| format!("There is no secret at {}.", file.display()))?;
    Ok(Some((stream, secret)))
}
