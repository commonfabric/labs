//! Skills that sessions acquired from a registry. Content is kept once, by
//! the digest of its files, and each acquisition is a record of the session
//! that made it. A named store holds content of one confidentiality, since
//! a sandbox mounts all of its content at once.

use crate::{
    fault,
    registry::{Budget, component, directory, open, read, valid_name},
};
use harness_loop::Fault;
use harness_records::{Digest, Label, SessionId, StatedOrigin};
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

const STORES: &str = "acquired-skills";
const STAGE: &str = "stage-";

/// How many acquisitions one session keeps.
pub(crate) const PER_SESSION: usize = 32;

/// One acquisition, as its session keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    /// `owner/repository/skill`, as the registry names it.
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub invocation: crate::registry::Invocation,
    pub commit: String,
    /// The skill's directory in the repository, empty for its root.
    pub directory: String,
    /// The digest of the sorted path-to-digest map, as for a pin.
    pub digest: Digest,
    pub files: BTreeMap<String, Digest>,
    /// The address of the skill's directory at the commit. A file's own
    /// address is this one followed by its path.
    pub source: String,
    pub acquired_ms: u64,
    pub origin: StatedOrigin,
}

/// A session's view of a file of an acquired skill.
pub(crate) enum Resource {
    Missing,
    Changed,
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug)]
pub(crate) struct Store {
    pub root: PathBuf,
    /// Separates the sessions of one work root from those of another that
    /// uses the same home, whose identifiers this harness cannot look up.
    work: String,
}

fn unavailable(error: impl std::fmt::Display) -> Fault {
    Fault {
        detail: Some(error.to_string()),
        ..fault("The store of acquired skills is unavailable.")
    }
}

fn work_key(work: &Path) -> String {
    Digest::of(work.as_os_str().as_encoded_bytes())
        .as_str()
        .into()
}

/// The entries of a directory this module made, which is empty until then.
/// It leaves out hidden files, which a desktop adds and this module never
/// makes.
fn names(path: &Path) -> io::Result<Vec<String>> {
    if let Err(error) = directory(path) {
        return match error.kind() {
            io::ErrorKind::NotFound => Ok(vec![]),
            _ => Err(error),
        };
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(path)? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    Ok(names)
}

/// Each file's digest. A skill's own digest is that of this map.
pub(crate) fn digests(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Digest> {
    files
        .iter()
        .map(|(path, bytes)| (path.clone(), Digest::of(bytes)))
        .collect()
}

/// Writes `bytes` under a name no reader can see half written, also after a
/// power loss. Content is not synced, since its digests show a loss.
fn publish(stage: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    let file = tempfile::Builder::new().prefix(STAGE).tempfile_in(stage)?;
    fs::write(file.path(), bytes)?;
    file.as_file().sync_all()?;
    file.persist(target)?;
    File::open(target.parent().unwrap())?.sync_all()
}

impl Store {
    /// Creates the store's directories, so that a sandbox can mount its
    /// content before the first acquisition, and fixes its confidentiality.
    pub fn new(home: &Path, work: &Path, name: &str, label: &Label) -> Result<Self, Fault> {
        if !valid_name(name) {
            return Err(fault(
                "A store of acquired skills needs a name of lowercase letters, digits and hyphens.",
            ));
        }
        if !label.0.integrity.is_empty() {
            return Err(fault("Acquired skills cannot assert integrity."));
        }
        let store = Self {
            root: home.join(STORES).join(name),
            work: work_key(work),
        };
        fs::create_dir_all(store.content()).map_err(unavailable)?;
        directory(&store.content()).map_err(unavailable)?;
        let _lock = store.lock().map_err(unavailable)?;
        let path = store.root.join("label.json");
        let kept = match read(&store.root, "label.json") {
            Ok(bytes) => serde_json::from_slice::<Label>(&bytes).map_err(unavailable)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                publish(&store.root, &path, &serde_json::to_vec(label).unwrap())
                    .map_err(unavailable)?;
                label.clone()
            }
            Err(error) => return Err(unavailable(error)),
        };
        if kept != *label {
            return Err(fault(
                "This store of acquired skills holds content with another label. Use another name.",
            ));
        }
        Ok(store)
    }

    pub fn content(&self) -> PathBuf {
        self.root.join("content")
    }

    fn sessions(&self) -> PathBuf {
        self.root.join("sessions").join(&self.work)
    }

    /// Excludes every other publication and removal, in any process.
    fn lock(&self) -> io::Result<File> {
        let dir = directory(&self.root)?;
        flock(&dir, FlockOperation::LockExclusive)?;
        Ok(dir)
    }

    fn read_record(sessions: &Path, session: &str, name: &str) -> io::Result<Record> {
        let record: Record =
            serde_json::from_slice(&read(sessions, &format!("{session}/{name}"))?)?;
        let digest = Digest::of(&serde_json::to_vec(&record.files)?);
        if digest != record.digest || !record.files.contains_key("SKILL.md") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(record)
    }

    /// The acquisitions of `session` that can be read, oldest first, and how
    /// many cannot.
    pub fn records(&self, session: &SessionId) -> io::Result<(Vec<Record>, usize)> {
        let sessions = self.sessions();
        if !component(session.as_str()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let names = names(&sessions.join(session.as_str()))?;
        let mut records: Vec<_> = names
            .iter()
            .filter_map(|name| Self::read_record(&sessions, session.as_str(), name).ok())
            .collect();
        records.sort_by(|a, b| (a.acquired_ms, &a.id).cmp(&(b.acquired_ms, &b.id)));
        let unreadable = names.len() - records.len();
        Ok((records, unreadable))
    }

    /// The record of one call, which a repeated call returns. A record that
    /// cannot be read is none, and the repeated call acquires again.
    pub fn record(&self, session: &SessionId, call: &Digest) -> Option<Record> {
        if !component(session.as_str()) {
            return None;
        }
        let name = format!("{}.json", call.as_str());
        Self::read_record(&self.sessions(), session.as_str(), &name).ok()
    }

    /// Whether the content still holds exactly the files of the record.
    pub fn intact(&self, record: &Record) -> bool {
        let mut files = BTreeMap::new();
        Budget::default()
            .scan(&self.content().join(record.digest.as_str()), "", &mut files)
            .is_ok()
            && files == record.files
    }

    pub fn resource(&self, record: &Record, path: &str) -> Resource {
        let Some(expected) = record.files.get(path) else {
            return Resource::Missing;
        };
        match read(&self.content().join(record.digest.as_str()), path) {
            Ok(bytes) if Digest::of(&bytes) == *expected => Resource::Bytes(bytes),
            _ => Resource::Changed,
        }
    }

    /// Stores the files and the record of `call`. Content that something
    /// changed after an earlier acquisition is replaced.
    pub fn publish(
        &self,
        session: &SessionId,
        call: &Digest,
        record: &Record,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> io::Result<()> {
        if !component(session.as_str())
            || digests(files) != record.files
            || Digest::of(&serde_json::to_vec(&record.files)?) != record.digest
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let _lock = self.lock()?;
        let target = self.content().join(record.digest.as_str());
        if !self.intact(record) {
            let stage = tempfile::Builder::new()
                .prefix(STAGE)
                .tempdir_in(&self.root)?;
            for (path, bytes) in files {
                let file = stage.path().join("files").join(path);
                fs::create_dir_all(file.parent().unwrap())?;
                fs::write(file, bytes)?;
            }
            if target.symlink_metadata().is_ok() {
                fs::rename(&target, stage.path().join("replaced"))?;
            }
            fs::rename(stage.path().join("files"), &target)?;
        }
        let own = self.sessions().join(session.as_str());
        fs::create_dir_all(&own)?;
        directory(&own)?;
        publish(
            &self.root,
            &own.join(format!("{}.json", call.as_str())),
            &serde_json::to_vec(record)?,
        )
    }

    /// Removes the records of sessions that `held` does not know, then the
    /// content that no record names.
    fn sweep(&self, held: &impl Fn(&SessionId) -> io::Result<bool>) -> io::Result<()> {
        let _lock = self.lock()?;
        let own = self.sessions();
        for session in names(&own)? {
            if !held(&SessionId(session.clone()))? {
                fs::remove_dir_all(own.join(session))?;
            }
        }
        let mut named = BTreeSet::new();
        let all = self.root.join("sessions");
        for work in names(&all)? {
            let sessions = all.join(work);
            for session in names(&sessions)? {
                for name in names(&sessions.join(&session))? {
                    let record = Self::read_record(&sessions, &session, &name)?;
                    named.insert(record.digest.as_str().to_owned());
                }
            }
        }
        for digest in names(&self.content())? {
            if !named.contains(&digest) {
                fs::remove_dir_all(self.content().join(digest))?;
            }
        }
        let root = directory(&self.root)?;
        for name in names(&self.root)? {
            if name.starts_with(STAGE) {
                let path = self.root.join(&name);
                match open(&root, &name, true) {
                    Ok(_) => fs::remove_dir_all(path)?,
                    Err(_) => fs::remove_file(path)?,
                }
            }
        }
        Ok(())
    }
}

/// Removes what sessions acquired once the session store no longer holds
/// them (RUN-20). `held` says whether it holds a session. A store with a
/// record that cannot be read keeps its content, and the others go on.
pub fn sweep(
    home: &Path,
    work: &Path,
    held: impl Fn(&SessionId) -> io::Result<bool>,
) -> io::Result<()> {
    let stores = home.join(STORES);
    let mut result = Ok(());
    for name in names(&stores)? {
        let store = Store {
            root: stores.join(name),
            work: work_key(work),
        };
        result = result.and(store.sweep(&held));
    }
    result
}
