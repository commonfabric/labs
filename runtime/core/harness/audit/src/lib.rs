//! Offline verification of the records of an exported session (RUN-19).
#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod files;
mod gaps;
pub use gaps::{GapSubject, Gaps};
mod passages;
pub use passages::{CitedResult, cited_passages};
mod references;
mod replay;
mod usage;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use commonfabric_core_identity::jose::Jws;
use harness_records::*;
use serde::Serialize;

type Result<T> = std::result::Result<T, &'static str>;

fn require(test: bool, clause: &'static str) -> Result<()> {
    if test { Ok(()) } else { Err(clause) }
}

/// The independently verified signer and scope of an export. A key in
/// the export alone proves consistency. Only a pin authenticates origin.
#[derive(Debug, Serialize)]
pub struct Verified {
    /// Root session named by the signed statement.
    pub session: SessionId,
    /// Public key of the exporter.
    pub signer: String,
    pub sessions: usize,
    pub events: usize,
    pub reduced_assurance: bool,
    /// A standalone child export lacks the parent that authorized it.
    pub missing_parent: bool,
    /// Files under `outputs/` whose digest is in no event and no handle. A
    /// process that ended between storing a file and recording its event
    /// leaves one, so a count above zero is no failure (AUD-3).
    pub unreferenced_outputs: usize,
    /// The failed checks that `observe` let pass, by check, subject and tool.
    /// An enforcing mode records none.
    pub gaps: Vec<Gaps>,
}

/// Verify an export without opening a home, store or gateway. Failures
/// identify the broken clause without echoing any private record.
pub fn audit(directory: &Path, signer: Option<&str>) -> Result<Verified> {
    verify(directory, signer).map(|(verified, _)| verified)
}

fn verify(directory: &Path, signer: Option<&str>) -> Result<(Verified, Records)> {
    let mut files = files::read(directory)?;
    let seal: ExportSeal =
        files::decode(&files.remove("seal.json").ok_or("RUN-18: missing seal")?)?;
    let digests = files
        .iter()
        .map(|(name, bytes)| (name.clone(), Digest::of(bytes)))
        .collect();
    let mut verified = Verified {
        session: seal.session.clone(),
        signer: seal.signer.clone(),
        sessions: 0,
        events: 0,
        reduced_assurance: false,
        missing_parent: false,
        unreferenced_outputs: 0,
        gaps: Vec::new(),
    };
    let root = session(&mut files, "", None, &mut verified)?;
    verified.missing_parent = root.snapshot.parent.is_some();
    require(files.is_empty(), "AH-ART-3: unexpected file")?;
    require(
        root.snapshot.session == seal.session
            && seal.schema == Stamp::current()
            && seal.digest == ExportSeal::chain(&digests),
        "RUN-19: broken export hash chain",
    )?;
    // The key has to be the one the stated signer is derived from.
    let jwk = &seal.header.jwk;
    let verified_signer = Jws {
        protected: &seal.protected,
        key_type: &jwk.kty,
        algorithm: &jwk.alg,
        public_key: &jwk.public,
        signature: &seal.signature,
    }
    .verify(&seal.statement())
    .ok();
    require(
        signer.is_none_or(|pin| pin == seal.signer)
            && verified_signer.is_some_and(|signer| signer.as_str() == seal.signer),
        "RUN-19: invalid signer or signature",
    )?;
    Ok((verified, root))
}

struct Records {
    passages: passages::ByRun,
    grant: Option<Vec<PromptEvidence>>,
    snapshot: Snapshot,
    events: Vec<Event>,
    handles: HandleTable,
    outputs: BTreeMap<Digest, Vec<u8>>,
}

impl Records {
    fn file(&self, digest: &Digest, bytes: u64) -> Result<&[u8]> {
        let content = self.outputs.get(digest).ok_or("AGENT-48: missing file")?;
        require(bytes == content.len() as u64, "AGENT-48: wrong file length")?;
        Ok(content)
    }

    fn value(&self, content: &Content) -> Result<serde_json::Value> {
        match content {
            Content::Inline(value) => Ok(value.clone()),
            Content::File(file) => serde_json::from_slice(self.file(&file.digest, file.bytes)?)
                .map_err(|_| "AGENT-48: invalid output"),
        }
    }
}

/// The files that events and handles name. A digest in a text names none.
fn named<'a>(events: &'a [Event], handles: &'a HandleTable) -> BTreeSet<&'a Digest> {
    let mut contents: Vec<&Content> = handles
        .entries
        .iter()
        .filter_map(|entry| Some(&entry.held.as_ref()?.content))
        .collect();
    let mut attachments: Vec<&Attachment> = Vec::new();
    for event in events {
        match &event.body {
            EventBody::TurnStarted(TurnStarted { parts, .. })
            | EventBody::TurnMessage(TurnMessage { parts, .. }) => {
                attachments.extend(parts.iter().filter_map(|part| part.content.as_image()));
            }
            EventBody::ModelMessage(message) => {
                if let Some(raw) = &message.raw {
                    contents.extend(raw.inputs.iter().chain(&raw.native_evidence));
                }
            }
            EventBody::ToolCallOutcome(out) => {
                if let Some(raw) = &out.raw {
                    contents.push(&raw.input);
                    if let Some(returned) = &raw.outcome {
                        contents.extend(&returned.raw);
                        attachments.extend(returned.view.iter().flat_map(|v| &v.attachments));
                    }
                }
            }
            _ => {}
        }
    }
    contents
        .into_iter()
        .filter_map(|content| match content {
            Content::File(file) => Some(&file.digest),
            Content::Inline(_) => None,
        })
        .chain(attachments.into_iter().map(|attachment| &attachment.digest))
        .collect()
}

fn read_snapshot(bytes: &[u8]) -> Result<Snapshot> {
    files::decode(bytes).or_else(|error| {
        let mut doc = serde_json::from_slice(bytes).map_err(|_| error)?;
        if !Snapshot::normalize_endpoints(&mut doc) {
            return Err(error);
        }
        files::decode(&serde_json::to_vec(&doc).map_err(|_| error)?)
    })
}

#[test]
fn historical_exports_normalize_only_the_old_endpoint_fields() {
    let mut doc: serde_json::Value =
        serde_json::from_str(include_str!("../../records/examples/Snapshot.session.json")).unwrap();
    let provider = &mut doc["profile"]["providers"][1];
    provider.as_object_mut().unwrap().remove("destination");
    let endpoint = &mut provider["source"]["tool_endpoint"];
    endpoint.as_object_mut().unwrap().remove("recipient");
    endpoint["spaces"] = serde_json::json!(["bakery"]);
    assert!(read_snapshot(&serde_json::to_vec(&doc).unwrap()).is_err());
    doc["schema"]["revision"] = 8.into();
    let stored = read_snapshot(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(
        stored.profile.providers[1].recipient(),
        Some(Recipient::Everyone)
    );
    doc["unknown"] = true.into();
    assert!(read_snapshot(&serde_json::to_vec(&doc).unwrap()).is_err());
}

/// Consume each file exactly once. Child names come from directory entries,
/// so even a malformed identifier in a record never becomes a path.
fn session(
    files: &mut files::Tree,
    prefix: &str,
    parent: Option<&Records>,
    verified: &mut Verified,
) -> Result<Records> {
    let mut take = |name: &str| {
        files
            .remove(&format!("{prefix}{name}"))
            .ok_or("AH-ART-1: incomplete export")
    };
    let snapshot = read_snapshot(&take("snapshot.json")?)?;
    let handles: HandleTable = files::decode(&take("handles.json")?)?;
    let events = files::lines::<Event>(&take("events.jsonl")?)?;
    let decisions = files::lines::<Event>(&take("decisions.jsonl")?)?;
    let transcript = files::lines::<TranscriptEntry>(&take("transcript.jsonl")?)?;
    let reports = files::lines::<TerminalReport>(&take("reports.jsonl")?)?;
    let usage: UsageLedger = files::decode(&take("usage.json")?)?;
    require(
        matches!(snapshot.schema.revision, 2..=10)
            && matches!(handles.schema.revision, 1..=3)
            && usage.schema == Stamp::current()
            && handles.session == snapshot.session
            && usage.session == snapshot.session
            && !events.is_empty(),
        "AH-ART-1: inconsistent session",
    )?;
    verified.sessions += 1;
    verified.events += events.len();
    gaps::count(&events, &mut verified.gaps);
    verified.reduced_assurance |= !snapshot.reduced_assurance.is_empty();
    let mut outputs = BTreeMap::new();
    let mut children = BTreeSet::new();
    let mut paths = Vec::new();
    for path in files.keys().filter_map(|name| name.strip_prefix(prefix)) {
        if let Some(name) = path.strip_prefix("outputs/") {
            paths.push(name.to_owned());
        } else if let Some(rest) = path.strip_prefix("children/") {
            children.insert(
                rest.split_once('/')
                    .ok_or("RUN-18: child directory")?
                    .0
                    .to_owned(),
            );
        }
    }
    for name in paths {
        let content = files
            .remove(&format!("{prefix}outputs/{name}"))
            .ok_or("AH-ART-1")?;
        let digest = Digest::of(&content);
        require(digest.as_str() == name, "AGENT-48: output digest")?;
        outputs.insert(digest, content);
    }
    let named = named(&events, &handles);
    verified.unreferenced_outputs += outputs
        .keys()
        .filter(|digest| !named.contains(digest))
        .count();
    let grant = match (&snapshot.parent, parent) {
        (Some(link), Some(parent)) => Some(parent.bindings(&link.call)?),
        _ => None,
    };
    let mut records = Records {
        passages: BTreeMap::new(),
        grant,
        snapshot,
        events,
        handles,
        outputs,
    };
    let mut descendants = BTreeMap::new();
    for name in children {
        let child = session(
            files,
            &format!("{prefix}children/{name}/"),
            Some(&records),
            verified,
        )?;
        let link = child
            .snapshot
            .parent
            .as_ref()
            .ok_or("AGENT-39: missing parent")?;
        let delegated = records.events.iter().any(|event| {
            let EventBody::ModelMessage(message) = &event.body else {
                return false;
            };
            event.run.as_ref() == Some(&link.run)
                && message
                    .calls
                    .iter()
                    .any(|c| c.call == link.call && c.tool == "delegate")
        });
        require(
            child.snapshot.session.as_str() == name
                && link.session == records.snapshot.session
                && delegated,
            "AGENT-39: wrong child",
        )?;
        require(
            descendants.insert(link.call.clone(), child).is_none(),
            "AGENT-43: duplicate child",
        )?;
    }
    records.replay(parent, &descendants, &usage)?;
    records.collect_passages(descendants)?;
    require(
        records
            .events
            .iter()
            .filter(|e| matches!(e.body, EventBody::Decision(_)))
            .eq(&decisions),
        "AH-CFC-16: decisions disagree with the log",
    )?;
    require(
        records.events.iter().filter_map(terminal).eq(&reports),
        "RUN-18: terminal reports",
    )?;
    records.transcript(&transcript)?;
    Ok(records)
}

fn terminal(event: &Event) -> Option<&TerminalReport> {
    match &event.body {
        EventBody::RunCompleted(end) | EventBody::RunFailed(end) | EventBody::RunCancelled(end) => {
            Some(&end.report)
        }
        _ => None,
    }
}

impl Records {
    fn transcript(&self, transcript: &[TranscriptEntry]) -> Result<()> {
        let mut entries = transcript.iter();
        for event in &self.events {
            let mut expect = |body| {
                require(
                    entries.next().is_some_and(|entry| {
                        entry.schema == Stamp::current()
                            && entry.session == event.session
                            && entry.run == event.run
                            && entry.time == event.time
                            && entry.position == event.position
                            && entry.body == body
                    }),
                    "AUD-6: transcript differs from event",
                )
            };
            match &event.body {
                EventBody::TurnStarted(TurnStarted { parts, .. })
                | EventBody::TurnMessage(TurnMessage { parts, .. }) => {
                    for part in parts {
                        expect(TranscriptBody::Prompt {
                            role: part.role,
                            content: part.content.clone(),
                        })?;
                    }
                }
                EventBody::ModelMessage(message) => {
                    let inputs = message.raw.as_ref().map_or(&[][..], |raw| &raw.inputs);
                    require(
                        inputs.len() == message.calls.len(),
                        "AGENT-53: missing input",
                    )?;
                    let mut calls = Vec::new();
                    for (call, input) in message.calls.iter().zip(inputs) {
                        self.value(input)?;
                        calls.push(TranscriptCall {
                            call: call.call.clone(),
                            tool: call.tool.clone(),
                            input: input.clone(),
                        });
                    }
                    expect(TranscriptBody::Model {
                        text: message.text.clone(),
                        calls,
                    })?;
                }
                EventBody::ToolCallOutcome(out) => expect(TranscriptBody::Tool {
                    call: out.record.call.clone(),
                    outcome: out.record.outcome.clone(),
                })?,
                EventBody::ContextReplaced(replaced) => {
                    if let Some(text) = &replaced.summary {
                        expect(TranscriptBody::Summary { text: text.clone() })?;
                    }
                }
                _ => {}
            }
        }
        require(entries.next().is_none(), "AUD-6: extra transcript entry")
    }
}

mod outcomes;
