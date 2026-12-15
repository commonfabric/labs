//! The Unix socket `serve` listens on, and the secrets beside it (RUN-12).
//!
//! The harness makes a secret for each entry of the configuration's
//! `connections.socket` and writes each to a file of its own beside the
//! socket. The configuration holds none of them. The secret a connection
//! presents says which entry it has.

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    os::unix::fs::{FileTypeExt, PermissionsExt},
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
    configuration::{CommandLine, Configuration, EntryName, SocketEntry},
    connection::{self, Access, Admission},
    private::{self, Exposure},
    service::{Grant, Service},
};

/// How many connections are served at a time. One more waits until another
/// ends.
pub const CONNECTIONS: usize = 128;

/// The wait after an accept that failed for want of something of the
/// system's, such as a free descriptor.
const ACCEPT_AGAIN: Duration = Duration::from_millis(100);

/// The file beside the socket at `socket` that holds the secret of the entry
/// `entry`.
pub fn secret_file(socket: &Path, entry: &EntryName) -> PathBuf {
    let mut name = socket.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.secret", entry.as_str()));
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
    /// entry of `configuration`. The directory that holds them is private to the harness's user, so no
    /// other user reaches the socket at any moment, and a socket another
    /// harness listens on is refused.
    pub async fn bind(path: &Path, configuration: &Configuration) -> Result<Self, String> {
        let shown = path.display();
        let directory = path
            .parent()
            .ok_or_else(|| format!("{shown} is not the path of a socket."))?;
        private::directory(directory)?;
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{shown} cannot be read: {error}.")),
            Ok(metadata) if !metadata.file_type().is_socket() => {
                return Err(format!("{shown} exists and is not a socket."));
            }
            Ok(_) => {
                if UnixStream::connect(path).await.is_ok() {
                    return Err(format!("Another process listens on {shown}."));
                }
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
        };
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("The mode of {shown} cannot be set: {error}."))?;
        let mut admits = Vec::new();
        for (name, entry) in entries(configuration) {
            let secret = private::random_hexadecimal::<32>()?;
            let file = secret_file(path, &name);
            private::write(&file, secret.as_bytes())?;
            socket.files.push(file);
            admits.push((Digest::of(secret.as_bytes()), Grant::socket(&entry)));
        }
        socket.admits = admits.into();
        Ok(socket)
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

/// Connects to the harness that listens at `path`, and returns the stream
/// with the secret its first request presents: that of the first entry that
/// may give `command`, or of the first entry where none may. `None` where no
/// process listens there.
pub(crate) async fn connect(
    path: &Path,
    configuration: &Configuration,
    command: Option<&CommandLine>,
) -> Result<Option<(UnixStream, String)>, String> {
    let Ok(stream) = UnixStream::connect(path).await else {
        return Ok(None);
    };
    let entries = entries(configuration);
    let gives = |entry: &SocketEntry| {
        command.is_none_or(|stated| entry.commands.admit(&stated.surface, &stated.subject))
    };
    let name = entries
        .iter()
        .find_map(|(name, entry)| gives(entry).then_some(name))
        .or(entries.keys().next())
        .ok_or("The socket has no entry.")?;
    let file = secret_file(path, name);
    let secret = private::read(&file, Exposure::None)?
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| format!("There is no secret at {}.", file.display()))?;
    Ok(Some((stream, secret)))
}
