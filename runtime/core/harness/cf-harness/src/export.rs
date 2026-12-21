//! The export of a session: its records as files (RUN-18).
//!
//! An export is one directory for the session and one under `children` for
//! each child. A file is written under another name and renamed when it is
//! complete and durable, so a file under a final name is whole (AH-ART-2).
//! Every path is a fixed name, a digest, or the identifier of a stored
//! session, so nothing is written outside the directory (AH-ART-3).

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use commonfabric_core_identity::{SigningKey, derive_secret, jose};
use harness_loop::run_usage;
use harness_records::{
    Digest, Event, EventBody, ExportSeal, HandleTable, Jwk, RunId, RunUsageEntry, SealHeader,
    SessionId, Stamp, TranscriptBody, TranscriptCall, TranscriptEntry, UsageLedger,
};
use harness_store::Store;
use rustix::fs::{Mode, OFlags};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::service::PAGE;

/// A directory of an export, held open. Everything in it is made and renamed
/// through this handle, and no link at a name is followed, so a link that is
/// put in the place of a directory while the export goes on leads nowhere.
struct Directory {
    held: File,
    path: PathBuf,
}

impl Directory {
    const OPENED: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    fn failed(path: &Path) -> impl Fn(rustix::io::Errno) -> String {
        let shown = path.display().to_string();
        move |error| format!("{shown}: {error}")
    }

    /// Opens the directory at `path`, which is not a link.
    fn open(path: &Path) -> Result<Self, String> {
        let held =
            rustix::fs::open(path, Self::OPENED, Mode::empty()).map_err(Self::failed(path))?;
        Ok(Self {
            held: held.into(),
            path: path.to_owned(),
        })
    }

    /// Opens the directory `name` of this one, which is not a link.
    fn inner(&self, name: &OsStr) -> Result<Self, String> {
        let path = self.path.join(name);
        let held = rustix::fs::openat(&self.held, name, Self::OPENED, Mode::empty())
            .map_err(Self::failed(&path))?;
        Ok(Self {
            held: held.into(),
            path,
        })
    }

    /// Makes the directory `name` in this one and opens it. Where there is
    /// one, it is opened. Where a link or anything else has the name, the
    /// export fails.
    fn make(&self, name: impl AsRef<OsStr>) -> Result<Self, String> {
        let name = name.as_ref();
        match rustix::fs::mkdirat(&self.held, name, Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => self.inner(name),
            Err(error) => Err(Self::failed(&self.path.join(name))(error)),
        }
    }

    fn is_empty(&self) -> Result<bool, String> {
        let failed = Self::failed(&self.path);
        for entry in rustix::fs::Dir::read_from(&self.held).map_err(&failed)? {
            let entry = entry.map_err(&failed)?;
            if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Makes what was created and renamed in the directory durable.
    fn sync(&self) -> Result<(), String> {
        self.held
            .sync_all()
            .map_err(|error| format!("{}: {error}", self.path.display()))
    }
}

/// A file of an export that is being written.
struct Unfinished<'a> {
    directory: &'a Directory,
    file: BufWriter<File>,
    hash: Sha256,
    unfinished: String,
    name: String,
}

impl<'a> Unfinished<'a> {
    fn create(directory: &'a Directory, name: &str) -> Result<Self, String> {
        let unfinished = format!(".{name}.unfinished");
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let path = directory.path.join(&unfinished);
        let file = rustix::fs::openat(
            &directory.held,
            unfinished.as_str(),
            flags,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(Directory::failed(&path))?;
        Ok(Self {
            directory,
            file: BufWriter::new(file.into()),
            hash: Sha256::new(),
            unfinished,
            name: name.to_owned(),
        })
    }

    fn failed(&self) -> impl Fn(std::io::Error) -> String + use<> {
        let shown = self.directory.path.join(&self.name).display().to_string();
        move |error| format!("{shown}: {error}")
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let failed = self.failed();
        self.hash.update(bytes);
        self.file.write_all(bytes).map_err(failed)
    }

    fn line<T: Serialize>(&mut self, record: &T) -> Result<(), String> {
        let mut line = serde_json::to_vec(record).map_err(|error| error.to_string())?;
        line.push(b'\n');
        self.write(&line)
    }

    fn finish(self) -> Result<Digest, String> {
        let failed = self.failed();
        let held = &self.directory.held;
        self.file
            .into_inner()
            .map_err(|error| failed(error.into_error()))?
            .sync_all()
            .map_err(&failed)?;
        rustix::fs::renameat(held, self.unfinished.as_str(), held, self.name.as_str())
            .map_err(|error| failed(error.into()))?;
        Ok(Digest::from_bytes(self.hash.finalize().into()))
    }
}

fn document<T: Serialize>(directory: &Directory, name: &str, record: &T) -> Result<Digest, String> {
    let mut file = Unfinished::create(directory, name)?;
    file.write(&serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?)?;
    file.write(b"\n")?;
    file.finish()
}

/// The entries of the transcript that `event` gives.
///
/// A message whose inputs are not one for each of its calls is not a record
/// the loop wrote, and fails the export: the transcript would leave a call
/// out.
fn entries(event: &Event) -> Result<Vec<TranscriptEntry>, String> {
    let bodies = match &event.body {
        EventBody::TurnStarted(started) => prompts(&started.parts),
        EventBody::TurnMessage(message) => prompts(&message.parts),
        EventBody::ModelMessage(message) => {
            let inputs = message.raw.as_ref().map_or(&[][..], |raw| &raw.inputs);
            if inputs.len() != message.calls.len() {
                return Err(format!(
                    "the event {} of {} lacks the inputs of its calls",
                    event.position, event.session
                ));
            }
            vec![TranscriptBody::Model {
                text: message.text.clone(),
                calls: message
                    .calls
                    .iter()
                    .zip(inputs)
                    .map(|(call, input)| TranscriptCall {
                        call: call.call.clone(),
                        tool: call.tool.clone(),
                        input: input.clone(),
                    })
                    .collect(),
            }]
        }
        EventBody::ToolCallOutcome(outcome) => vec![TranscriptBody::Tool {
            call: outcome.record.call.clone(),
            outcome: outcome.record.outcome.clone(),
        }],
        EventBody::ContextReplaced(replaced) => replaced
            .summary
            .iter()
            .map(|text| TranscriptBody::Summary { text: text.clone() })
            .collect(),
        _ => Vec::new(),
    };
    Ok(bodies
        .into_iter()
        .map(|body| TranscriptEntry {
            schema: Stamp::current(),
            session: event.session.clone(),
            position: event.position,
            time: event.time,
            run: event.run.clone(),
            body,
        })
        .collect())
}

fn prompts(parts: &[harness_records::RecordedPart]) -> Vec<TranscriptBody> {
    parts
        .iter()
        .map(|part| TranscriptBody::Prompt {
            role: part.role,
            content: part.content.clone(),
        })
        .collect()
}

/// Writes the records of `session` and of its children into the directory
/// `directory`, which the export makes, and returns the path of each file
/// relative to it. A directory that exists is refused unless it is empty,
/// and so is a link.
pub fn write(store: &Store, session: &SessionId, directory: &Path) -> Result<Vec<String>, String> {
    let absolute = std::path::absolute(directory).map_err(|error| error.to_string())?;
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(format!("{} is no name of a directory", directory.display()));
    };
    // The operator named the path, so a link above its last part is
    // followed.
    let parent = parent
        .canonicalize()
        .map_err(|error| format!("{}: {error}", parent.display()))?;
    write_below(store, session, &parent, Path::new(name))
}

pub(crate) fn signing_key(salt: &[u8; 32]) -> SigningKey {
    SigningKey::from_seed(&derive_secret(salt, "harness-export"))
}

/// Writes an export into the directory `below` of `root`, as [`write`] does.
/// Every directory from `root` down is opened by its name in the one above
/// it, and none may be a link.
pub(crate) fn write_below(
    store: &Store,
    session: &SessionId,
    root: &Path,
    below: &Path,
) -> Result<Vec<String>, String> {
    let mut parts = below.components().map(|part| part.as_os_str());
    let last = parts
        .next_back()
        .ok_or("the export names no directory of its own")?;
    let parent = parts.try_fold(Directory::open(root)?, |held, part| held.inner(part))?;
    let directory = parent.make(last)?;
    if !directory.is_empty()? {
        return Err(format!("{} is not empty", directory.path.display()));
    }
    let mut files = BTreeMap::new();
    let salt = session_files(store, session, &directory, "", &mut files)?;
    // Sign exactly what was written through the held descriptors. A reader
    // can pin the same key across exports of this session.
    let key = signing_key(&salt);
    let jwk = jose::jwk(key.public_key());
    let mut seal = ExportSeal {
        schema: Stamp::current(),
        session: session.clone(),
        signer: key.did().to_string(),
        protected: jose::PROTECTED.into(),
        header: SealHeader {
            jwk: Jwk {
                alg: jwk.alg.into(),
                kty: jwk.kty.into(),
                public: jwk.public,
            },
        },
        signature: String::new(),
        digest: ExportSeal::chain(&files),
    };
    seal.signature = jose::sign(&key, &seal.statement()).map_err(|error| error.to_string())?;
    files.insert(
        "seal.json".into(),
        document(&directory, "seal.json", &seal)?,
    );
    directory.sync()?;
    parent.sync()?;
    Ok(files.into_keys().collect())
}

fn session_files(
    store: &Store,
    session: &SessionId,
    directory: &Directory,
    prefix: &str,
    files: &mut BTreeMap<String, Digest>,
) -> Result<[u8; 32], String> {
    let failed = |error: harness_store::StoreError| error.to_string();
    let stored = store
        .session(session)
        .map_err(failed)?
        .ok_or_else(|| format!("the store holds no session {session}"))?;
    let mut wrote = |name: &str, digest| {
        files.insert(format!("{prefix}{name}"), digest);
    };
    let salt = stored.salt;
    wrote(
        "snapshot.json",
        document(directory, "snapshot.json", &stored.snapshot)?,
    );

    let mut events = Unfinished::create(directory, "events.jsonl")?;
    let mut transcript = Unfinished::create(directory, "transcript.jsonl")?;
    let mut decisions = Unfinished::create(directory, "decisions.jsonl")?;
    let mut reports = Unfinished::create(directory, "reports.jsonl")?;
    let mut usage: BTreeMap<usize, RunUsageEntry> = BTreeMap::new();
    let mut runs: Vec<RunId> = Vec::new();
    let mut next = 0;
    while next < stored.next_position {
        let page = store.events(session, next, PAGE).map_err(failed)?;
        if page.is_empty() {
            return Err(format!("the log of {session} ends at position {next}"));
        }
        for event in page {
            if event.position >= stored.next_position {
                break;
            }
            next = event.position + 1;
            events.line(&event)?;
            for entry in entries(&event)? {
                transcript.line(&entry)?;
            }
            match &event.body {
                EventBody::TurnStarted(started) => runs.push(started.run.clone()),
                EventBody::Decision(_) => decisions.line(&event)?,
                EventBody::Usage(record) => {
                    if let Some(place) = event
                        .run
                        .as_ref()
                        .and_then(|run| runs.iter().position(|held| held == run))
                    {
                        usage
                            .entry(place)
                            .or_insert_with(|| no_usage(&runs[place]))
                            .records
                            .push(record.clone());
                    }
                }
                EventBody::RunCompleted(ended)
                | EventBody::RunFailed(ended)
                | EventBody::RunCancelled(ended) => {
                    reports.line(&ended.report)?;
                    let place = runs.iter().position(|run| *run == ended.report.run);
                    if let Some(place) = place {
                        usage
                            .entry(place)
                            .or_insert_with(|| no_usage(&runs[place]))
                            .totals = ended.report.usage.clone();
                    }
                }
                _ => {}
            }
        }
    }
    for (name, file) in [
        ("events.jsonl", events),
        ("transcript.jsonl", transcript),
        ("decisions.jsonl", decisions),
        ("reports.jsonl", reports),
    ] {
        wrote(name, file.finish()?);
    }

    wrote(
        "handles.json",
        document(
            directory,
            "handles.json",
            &HandleTable {
                schema: Stamp::current(),
                session: session.clone(),
                entries: store.handles(session).map_err(failed)?,
            },
        )?,
    );

    // A run in flight has no report yet, so its totals are those of its own
    // records so far.
    let ended = |entry: &RunUsageEntry| entry.totals != run_usage(&[], Vec::new());
    let ledger = UsageLedger {
        schema: Stamp::current(),
        session: session.clone(),
        runs: usage
            .into_values()
            .map(|mut entry| {
                if !ended(&entry) {
                    entry.totals = run_usage(&entry.records, Vec::new());
                }
                entry
            })
            .collect(),
    };
    wrote("usage.json", document(directory, "usage.json", &ledger)?);

    let digests = outputs(store, session)?;
    if !digests.is_empty() {
        let outputs = directory.make("outputs")?;
        for digest in digests {
            let mut file = Unfinished::create(&outputs, digest.as_str())?;
            file.write(&store.read_file(session, &digest).map_err(failed)?)?;
            wrote(&format!("outputs/{digest}"), file.finish()?);
        }
        outputs.sync()?;
    }

    let stored = store.children(session).map_err(failed)?;
    if !stored.is_empty() {
        let children = directory.make("children")?;
        for child in stored {
            let own = children.make(child.as_str())?;
            let prefix = format!("{prefix}children/{child}/");
            session_files(store, &child, &own, &prefix, files)?;
        }
        children.sync()?;
    }
    directory.sync()?;
    Ok(salt)
}

fn no_usage(run: &RunId) -> RunUsageEntry {
    RunUsageEntry {
        run: run.clone(),
        records: Vec::new(),
        totals: run_usage(&[], Vec::new()),
    }
}

/// The digests of the session's files of outputs and attachments, in order.
fn outputs(store: &Store, session: &SessionId) -> Result<Vec<Digest>, String> {
    let directory = store
        .directory(session)
        .map_err(|error| error.to_string())?;
    let held = match fs::read_dir(&directory) {
        Ok(held) => held,
        // A session with no file has no directory.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", directory.display())),
    };
    let mut digests = Vec::new();
    for entry in held {
        let entry = entry.map_err(|error| error.to_string())?;
        // A file that the store has not finished has another name.
        if let Some(digest) = entry
            .file_name()
            .to_str()
            .and_then(|name| Digest::new(name).ok())
        {
            digests.push(digest);
        }
    }
    digests.sort();
    Ok(digests)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use harness_kit::temp::TempDir;
    use harness_records::EventBody;

    use super::*;

    #[test]
    fn ah_art_3_no_link_in_the_place_of_a_directory_is_followed() {
        let place = TempDir::new("export").unwrap();
        let (root, other) = (place.path().join("root"), place.path().join("other"));
        for directory in [&root, &other] {
            fs::create_dir(directory).unwrap();
        }
        let store = Store::open(&place.path().join("store"), Default::default()).unwrap();
        let session = SessionId::from("ses-none");
        // At the destination, and above it once the path was checked.
        symlink(&other, root.join("link")).unwrap();
        for below in ["link", "link/one"] {
            assert!(write_below(&store, &session, &root, Path::new(below)).is_err());
        }
        assert!(write(&store, &session, &root.join("link")).is_err());

        // A directory of the export that is replaced while it is written.
        let held = Directory::open(&root).unwrap().make("export").unwrap();
        fs::rename(root.join("export"), root.join("moved")).unwrap();
        symlink(&other, root.join("export")).unwrap();
        document(&held, "snapshot.json", &"held").unwrap();
        assert!(root.join("moved/snapshot.json").exists());
        symlink(&other, root.join("moved/children")).unwrap();
        assert!(held.make("children").is_err());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    }

    #[test]
    fn a_message_that_lacks_the_input_of_a_call_fails_the_export() {
        let mut event: Event = serde_json::from_value(serde_json::json!({
            "schema": { "name": "Event", "revision": 2 }, "session": "ses-1", "position": 3,
            "id": "ses-1-e3", "time": 1, "kind": "model-message",
            "body": {
                "response": "r", "attempt": "a",
                "calls": [{ "call": "call-1", "tool": "list",
                            "input": { "text": "{}", "bytes": 2, "bound": 256 } }],
                "raw": { "inputs": [{ "inline": {} }] },
            },
        }))
        .unwrap();
        assert_eq!(entries(&event).unwrap().len(), 1);
        let EventBody::ModelMessage(message) = &mut event.body else {
            unreachable!("the event is a model's message");
        };
        message.raw.as_mut().unwrap().inputs.clear();
        assert!(entries(&event).is_err());
    }
}
