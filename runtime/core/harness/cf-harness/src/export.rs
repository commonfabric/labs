//! The export of a session: its records as files (RUN-18).
//!
//! An export is one directory for the session and one under `children` for
//! each child. A file is written under another name and renamed when it is
//! complete and durable, so a file under a final name is whole (AH-ART-2).
//! Every path is a fixed name, a digest, or the identifier of a stored
//! session, so nothing is written outside the directory (AH-ART-3).

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use harness_loop::run_usage;
use harness_records::{
    Digest, Event, EventBody, HandleTable, RunId, RunUsageEntry, SessionId, Stamp, TranscriptBody,
    TranscriptCall, TranscriptEntry, UsageLedger,
};
use harness_store::Store;
use serde::Serialize;

use crate::service::PAGE;

/// A file of an export that is being written.
struct Unfinished {
    file: BufWriter<File>,
    path: PathBuf,
    finished: PathBuf,
}

impl Unfinished {
    fn create(directory: &Path, name: &str) -> Result<Self, String> {
        let path = directory.join(format!(".{name}.unfinished"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Self {
            file: BufWriter::new(file),
            path,
            finished: directory.join(name),
        })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.file
            .write_all(bytes)
            .map_err(|error| format!("{}: {error}", self.path.display()))
    }

    fn line<T: Serialize>(&mut self, record: &T) -> Result<(), String> {
        let mut line = serde_json::to_vec(record).map_err(|error| error.to_string())?;
        line.push(b'\n');
        self.write(&line)
    }

    fn finish(self) -> Result<(), String> {
        let Self {
            file,
            path,
            finished,
        } = self;
        let failed = |error: std::io::Error| format!("{}: {error}", path.display());
        file.into_inner()
            .map_err(|error| failed(error.into_error()))?
            .sync_all()
            .map_err(failed)?;
        fs::rename(&path, &finished).map_err(failed)
    }
}

fn document<T: Serialize>(directory: &Path, name: &str, record: &T) -> Result<(), String> {
    let mut file = Unfinished::create(directory, name)?;
    file.write(&serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?)?;
    file.write(b"\n")?;
    file.finish()
}

fn make(directory: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))
}

/// The entries of the transcript that `event` gives.
fn entries(event: &Event) -> Vec<TranscriptEntry> {
    let bodies = match &event.body {
        EventBody::TurnStarted(started) => prompts(&started.parts),
        EventBody::TurnMessage(message) => prompts(&message.parts),
        EventBody::ModelMessage(message) => {
            let inputs = message.raw.as_ref().map_or(&[][..], |raw| &raw.inputs);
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
    bodies
        .into_iter()
        .map(|body| TranscriptEntry {
            schema: Stamp::current(),
            session: event.session.clone(),
            position: event.position,
            time: event.time,
            run: event.run.clone(),
            body,
        })
        .collect()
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

/// Writes the records of `session` and of its children under `directory`,
/// which the export makes, and returns the path of each file relative to
/// it. A directory that exists is refused unless it is empty.
pub fn write(store: &Store, session: &SessionId, directory: &Path) -> Result<Vec<String>, String> {
    match fs::read_dir(directory) {
        Ok(mut held) => {
            if held.next().is_some() {
                return Err(format!("{} is not empty", directory.display()));
            }
        }
        Err(_) => make(directory)?,
    }
    let mut files = Vec::new();
    session_files(store, session, directory, "", &mut files)?;
    files.sort();
    Ok(files)
}

fn session_files(
    store: &Store,
    session: &SessionId,
    directory: &Path,
    prefix: &str,
    files: &mut Vec<String>,
) -> Result<(), String> {
    let failed = |error: harness_store::StoreError| error.to_string();
    let stored = store
        .session(session)
        .map_err(failed)?
        .ok_or_else(|| format!("the store holds no session {session}"))?;
    let mut wrote = |name: &str| files.push(format!("{prefix}{name}"));

    document(directory, "snapshot.json", &stored.snapshot)?;
    wrote("snapshot.json");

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
            for entry in entries(&event) {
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
        file.finish()?;
        wrote(name);
    }

    document(
        directory,
        "handles.json",
        &HandleTable {
            schema: Stamp::current(),
            session: session.clone(),
            entries: store.handles(session).map_err(failed)?,
        },
    )?;
    wrote("handles.json");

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
    document(directory, "usage.json", &ledger)?;
    wrote("usage.json");

    for digest in outputs(store, session)? {
        let outputs = directory.join("outputs");
        if !outputs.exists() {
            make(&outputs)?;
        }
        let mut file = Unfinished::create(&outputs, digest.as_str())?;
        file.write(&store.read_file(session, &digest).map_err(failed)?)?;
        file.finish()?;
        wrote(&format!("outputs/{digest}"));
    }

    for child in store.children(session).map_err(failed)? {
        let children = directory.join("children");
        if !children.exists() {
            make(&children)?;
        }
        let own = children.join(child.as_str());
        make(&own)?;
        session_files(
            store,
            &child,
            &own,
            &format!("{prefix}children/{child}/"),
            files,
        )?;
    }
    File::open(directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("{}: {error}", directory.display()))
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
