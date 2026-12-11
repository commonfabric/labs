//! Durable stages of a bounded, explicitly bound effect.

use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{Label, is_more_restrictive_cnf, join_confidentiality, join_labels};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_BYTES: usize = 32 * 1024;

type Result<T> = std::result::Result<T, Error>;

/// A rejected capability or a storage failure.
#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    Encoding(serde_json::Error),
    Refused,
    Conflict,
    Missing,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(error) => write!(f, "Effect database failed: {error}"),
            Self::Encoding(error) => write!(f, "Effect encoding failed: {error}"),
            Self::Refused => f.write_str("Effect refused"),
            Self::Conflict => f.write_str("Conflicting effect request"),
            Self::Missing => f.write_str("Effect not available"),
        }
    }
}

impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(value: rusqlite::Error) -> Self {
        Self::Database(value)
    }
}
impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        Self::Encoding(value)
    }
}

/// The sink bound by a trusted host, including its confidentiality ceiling.
pub struct Sink<'a> {
    pub name: &'a str,
    pub endpoint: &'a str,
    pub ceiling: &'a Label,
    pub reply: &'a Label,
    pub idempotent: bool,
}

/// A trusted compiled handler's enqueue instruction.
pub struct Enqueue<'a> {
    pub id: Id,
    pub actor: &'a str,
    pub retry: &'a str,
    pub payload: &'a str,
    pub payload_label: &'a Label,
    pub branch_label: &'a Label,
    pub expires_at: i64,
}

/// One reserved attempt to pass to the sink's bound connector.
pub struct Attempt {
    id: String,
    pub payload: String,
    pub sink: String,
    pub stream_allowed: bool,
}

impl Attempt {
    /// The stable idempotency key used for all retries.
    pub fn key(&self) -> &str {
        &self.id
    }
}

/// Dispatcher's next step after its transactional checks.
pub enum Dispatch {
    Send(Attempt),
    Finish { stream_allowed: bool },
    Refused,
}

/// Outcome from decoding the sink's typed response.
#[derive(Clone)]
pub enum Outcome {
    Text(String),
    Record(serde_json::Map<String, Value>),
    InvalidResponse,
    Error,
    Unknown,
    Cancelled,
}

/// Installs durable request, reservation, response, and egress state.
pub fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS crr_effect_mint (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), key BLOB NOT NULL CHECK(length(key)=32)
        ) STRICT;
        CREATE TABLE IF NOT EXISTS crr_outbox (
            id TEXT PRIMARY KEY, actor TEXT NOT NULL, retry TEXT NOT NULL, sink TEXT NOT NULL,
            payload TEXT, digest BLOB NOT NULL CHECK(length(digest)=32), label BLOB NOT NULL,
            expires INTEGER NOT NULL, cancelled INTEGER NOT NULL DEFAULT 0,
            UNIQUE(actor,retry)
        ) STRICT;
        CREATE TABLE IF NOT EXISTS crr_effect_attempt (
            id TEXT PRIMARY KEY REFERENCES crr_outbox(id), endpoint TEXT NOT NULL, actor TEXT NOT NULL,
            digest BLOB NOT NULL CHECK(length(digest)=32), idempotent INTEGER NOT NULL
        ) STRICT;
        CREATE TABLE IF NOT EXISTS crr_effect_egress (
            id TEXT PRIMARY KEY REFERENCES crr_outbox(id), kind TEXT NOT NULL, body TEXT,
            label BLOB NOT NULL
        ) STRICT;
        CREATE TABLE IF NOT EXISTS crr_effect_response (
            id TEXT PRIMARY KEY REFERENCES crr_outbox(id), kind TEXT NOT NULL, body TEXT,
            label BLOB NOT NULL
        ) STRICT;
    ")?;
    Ok(())
}

/// Enqueues one request with the handler's other authorized changes.
pub fn enqueue(
    tx: &Transaction<'_>,
    req: &Enqueue<'_>,
    sink: &Sink<'_>,
    allowed: bool,
) -> Result<String> {
    let label = join_labels(req.payload_label, req.branch_label);
    if !allowed || req.payload.len() > MAX_BYTES || !flows(&label, sink.ceiling) {
        return Err(Error::Refused);
    }
    let digest = hash(req.payload);
    let label = serde_json::to_vec(&label)?;
    let previous: Option<(String, String, Vec<u8>, Vec<u8>)> = tx
        .query_row(
            "SELECT id,sink,digest,label FROM crr_outbox WHERE actor=? AND retry=?",
            params![req.actor, req.retry],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    if let Some((id, name, saved_digest, saved_label)) = previous {
        return if name == sink.name && saved_digest == digest && saved_label == label {
            Ok(id)
        } else {
            Err(Error::Conflict)
        };
    }
    let id = req.id.to_string();
    tx.execute(
        "INSERT INTO crr_outbox(id,actor,retry,sink,payload,digest,label,expires)
        VALUES(?,?,?,?,?,?,?,?)",
        params![
            id,
            req.actor,
            req.retry,
            sink.name,
            req.payload,
            digest,
            label,
            req.expires_at
        ],
    )?;
    Ok(id)
}

/// Rechecks current authority and reserves the endpoint binding before the send.
pub fn reserve(
    tx: &Transaction<'_>,
    id: &str,
    actor: &str,
    now: i64,
    sink: &Sink<'_>,
    allowed: bool,
) -> Result<Dispatch> {
    let row = tx.query_row(
        "SELECT sink,payload,digest,label,expires,cancelled FROM crr_outbox WHERE id=? AND actor=?",
        params![id, actor], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Vec<u8>>(2)?,
            r.get::<_, Vec<u8>>(3)?, r.get::<_, i64>(4)?, r.get::<_, bool>(5)?,
        )),
    ).optional()?.ok_or(Error::Missing)?;
    let (name, payload, digest, label, expiry, cancelled) = row;
    let label: Label = serde_json::from_slice(&label)?;
    let stream_allowed = label.confidentiality.is_empty() && sink.reply.confidentiality.is_empty();
    let prior = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_effect_egress WHERE id=?1)
          OR EXISTS(SELECT 1 FROM crr_effect_response WHERE id=?1)",
        [id],
        |r| r.get::<_, bool>(0),
    )?;
    if prior {
        return Ok(Dispatch::Finish { stream_allowed });
    }
    let Some(payload) = payload else {
        return Ok(Dispatch::Refused);
    };
    let existing: Option<(String, Vec<u8>, bool)> = tx
        .query_row(
            "SELECT endpoint,digest,idempotent FROM crr_effect_attempt WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if existing
        .as_ref()
        .is_some_and(|(_, _, idempotent)| !idempotent)
    {
        record(tx, id, Outcome::Unknown, sink)?;
        return Ok(Dispatch::Finish { stream_allowed });
    }
    if cancelled
        || !allowed
        || expiry < now
        || name != sink.name
        || digest != hash(&payload)
        || !flows(&label, sink.ceiling)
    {
        if existing.is_none() {
            tx.execute(
                "INSERT INTO crr_effect_response
                SELECT id,CASE WHEN cancelled=1 THEN 'cancelled' ELSE 'error' END,NULL,label
                FROM crr_outbox WHERE id=?",
                [id],
            )?;
            discard_terminal_payload(tx, id)?;
        } else {
            record(tx, id, Outcome::Unknown, sink)?;
        }
        return Ok(Dispatch::Refused);
    }
    if let Some((endpoint, saved, idempotent)) = existing {
        if endpoint != sink.endpoint || saved != digest || idempotent != sink.idempotent {
            return Err(Error::Conflict);
        }
    } else {
        tx.execute(
            "INSERT INTO crr_effect_attempt VALUES(?,?,?,?,?)",
            params![id, sink.endpoint, actor, digest, sink.idempotent],
        )?;
    }
    Ok(Dispatch::Send(Attempt {
        id: id.to_owned(),
        payload,
        sink: name,
        stream_allowed,
    }))
}

/// Records one terminal connector observation for a previously reserved key.
pub fn record(tx: &Transaction<'_>, id: &str, outcome: Outcome, sink: &Sink<'_>) -> Result<()> {
    let Some(bytes): Option<Vec<u8>> = tx
        .query_row(
            "SELECT label FROM crr_outbox JOIN crr_effect_attempt USING(id) WHERE id=? AND sink=?",
            params![id, sink.name],
            |row| row.get(0),
        )
        .optional()?
    else {
        return Err(Error::Missing);
    };
    let request: Label = serde_json::from_slice(&bytes)?;
    let (kind, body) = match outcome {
        Outcome::Text(body) if body.len() <= MAX_BYTES => ("text", Some(body)),
        Outcome::Record(fields) => {
            let body = serde_json::to_string(&fields)?;
            if body.len() <= MAX_BYTES {
                ("record", Some(body))
            } else {
                ("error", None)
            }
        }
        Outcome::Text(_) | Outcome::InvalidResponse | Outcome::Error => ("error", None),
        Outcome::Unknown => ("unknown", None),
        Outcome::Cancelled => ("cancelled", None),
    };
    let label = Label {
        confidentiality: join_confidentiality(
            &request.confidentiality,
            &sink.reply.confidentiality,
        ),
        integrity: if body.is_some() {
            sink.reply.integrity.clone()
        } else {
            Vec::new()
        },
    };
    tx.execute(
        "INSERT INTO crr_effect_egress VALUES(?,?,?,?) ON CONFLICT(id) DO NOTHING",
        params![id, kind, body, serde_json::to_vec(&label)?],
    )?;
    Ok(())
}

/// Clears the pending request after making its recorded response durable.
pub fn finish(tx: &Transaction<'_>, id: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO crr_effect_response
        SELECT * FROM crr_effect_egress WHERE id=? ON CONFLICT(id) DO NOTHING",
        [id],
    )?;
    discard_terminal_payload(tx, id)
}

fn discard_terminal_payload(tx: &Transaction<'_>, id: &str) -> Result<()> {
    tx.execute("UPDATE crr_outbox SET payload=NULL WHERE id=?1 AND payload IS NOT NULL AND EXISTS(SELECT 1 FROM crr_effect_response WHERE id=?1)", [id])?;
    Ok(())
}

/// Tests whether a cancellation arrived before the connector opened.
pub fn cancellation_requested(tx: &Transaction<'_>, id: &str) -> Result<bool> {
    Ok(
        tx.query_row("SELECT cancelled FROM crr_outbox WHERE id=?", [id], |row| {
            row.get(0)
        })?,
    )
}

/// Persists a cancellation request for an unresolved item owned by this actor.
pub fn cancel(tx: &Transaction<'_>, id: &str, actor: &str) -> Result<bool> {
    Ok(tx.execute(
        "UPDATE crr_outbox SET cancelled=1 WHERE id=? AND actor=? AND cancelled=0
        AND NOT EXISTS(SELECT 1 FROM crr_effect_response WHERE id=?1)
        AND NOT EXISTS(SELECT 1 FROM crr_effect_egress WHERE id=?1)",
        params![id, actor],
    )? != 0)
}

/// Reads response bytes only after both labels admit the authenticated principal.
pub fn status(tx: &Transaction<'_>, id: &str, actor: &str, now: u64) -> Result<Value> {
    let (cancelled, request_label, response_label) = tx
        .query_row(
            "SELECT cancelled,crr_outbox.label,response.label FROM crr_outbox
         LEFT JOIN crr_effect_response AS response USING(id) WHERE id=? AND actor=?",
            params![id, actor],
            |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Option<Vec<u8>>>(2)?,
                ))
            },
        )
        .optional()?
        .ok_or(Error::Missing)?;
    let facts = [commonfabric_core_kernel::Atom::User(actor.to_owned())];
    let principal = commonfabric_core_kernel::make_principal(now, &facts);
    for bytes in std::iter::once(&request_label).chain(response_label.iter()) {
        let label: Label = serde_json::from_slice(bytes)?;
        if !commonfabric_core_kernel::can_access(&principal, &label) {
            return Err(Error::Missing);
        }
    }
    if response_label.is_some() {
        let (kind, body) = tx.query_row(
            "SELECT kind,body FROM crr_effect_response WHERE id=?",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )?;
        if kind == "record" {
            let value: serde_json::Map<String, Value> =
                serde_json::from_str(&body.ok_or(Error::Missing)?)?;
            return Ok(json!({"kind":"record","value":value}));
        }
        return Ok(json!({"kind":kind,"text":body}));
    }
    Ok(json!({"kind":if cancelled { "cancelled" } else { "pending" }}))
}

fn hash(payload: &str) -> [u8; 32] {
    Sha256::digest(payload.as_bytes()).into()
}

fn flows(label: &Label, ceiling: &Label) -> bool {
    is_more_restrictive_cnf(&label.confidentiality, &ceiling.confidentiality)
}

pub mod journal;
