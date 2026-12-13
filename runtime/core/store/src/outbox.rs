//! Durable effect attempts, create-only egress, and response inputs (EFFECT-11).

use commonfabric_core_kernel::Label;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    LabelClassId,
    binding::{Error, Result, Store, Writer},
    events::{EventAdmission, EventTarget, PrincipalId, enqueue_internal},
    labels::{GrantId, LabelStore},
    log::LoggedArgument,
    park::lock::sidecar,
    schema::install_outbox,
};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS outbox (
    idempotency_key BLOB PRIMARY KEY, batch INTEGER NOT NULL, sink BLOB NOT NULL,
    payload BLOB NOT NULL, digest BLOB NOT NULL, label INTEGER NOT NULL,
    principal BLOB NOT NULL, expires_at_ms INTEGER NOT NULL,
    state INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS outbox_attempts (
    request_id BLOB NOT NULL, attempt INTEGER NOT NULL, reservation BLOB NOT NULL,
    PRIMARY KEY(request_id, attempt)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS outbox_egress (
    request_id BLOB NOT NULL, attempt INTEGER NOT NULL, outcome BLOB NOT NULL,
    PRIMARY KEY(request_id, attempt)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS outbox_responses (
    request_id BLOB PRIMARY KEY, ingress INTEGER UNIQUE NOT NULL,
    response BLOB NOT NULL, label INTEGER NOT NULL
) WITHOUT ROWID;";

// The mint identifies both the request and its deduplication key. The
// sequencer writes its columns first and the batch hook binds the rest.
pub(crate) const EXTEND_QUEUE: &str = "
ALTER TABLE outbox ADD COLUMN request_id BLOB AS (idempotency_key);
ALTER TABLE outbox ADD COLUMN sink_id BLOB AS (sink);
ALTER TABLE outbox ADD COLUMN payload_bytes BLOB AS (payload);
ALTER TABLE outbox ADD COLUMN request_label INTEGER AS (label);
ALTER TABLE outbox ADD COLUMN enqueued_at_ms INTEGER;
ALTER TABLE outbox ADD COLUMN repeatable INTEGER;
ALTER TABLE outbox ADD COLUMN canceled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE outbox ADD COLUMN binding BLOB;
ALTER TABLE outbox ADD COLUMN attempt INTEGER NOT NULL DEFAULT 0;
CREATE INDEX outbox_ready ON outbox(state, batch) WHERE binding IS NOT NULL;";

pub type RequestId = [u8; 32];
pub type SinkId = [u8; 32];

/// State codes in the space file. Only the first three need dispatcher work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum State {
    Pending,
    Reserved,
    Sent,
    Completed,
    Fenced,
    Canceled,
    Expired,
}

impl State {
    fn decode(code: u8) -> Result<Self> {
        [
            Self::Pending,
            Self::Reserved,
            Self::Sent,
            Self::Completed,
            Self::Fenced,
            Self::Canceled,
            Self::Expired,
        ]
        .get(code as usize)
        .copied()
        .ok_or(Error::Format("Invalid outbox state"))
    }
}

/// Fixed classes keep connector diagnostics and credentials out of durable results.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Failure {
    Denied,
    Canceled,
    Expired,
    Digest,
    Destination,
    Decode,
    Timeout,
    Closed,
    Connector,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum OutboxResponse {
    Ok(#[serde(with = "serde_bytes")] Vec<u8>),
    Error(Failure),
    Unknown,
}

/// Authority and response destination captured from the accepted event.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub grant: GrantId,
    pub idempotent: bool,
    pub response_label: Label,
    pub instance: [u8; 32],
    pub handler: u32,
    pub owning_row: Option<[u8; 32]>,
}

/// Completes a sequencer entry inside its own batch. Refused overlays have
/// no matching row, including when another batch already used this key.
pub fn bind(
    writer: &Writer<'_>,
    batch: u64,
    key: RequestId,
    time: i64,
    repeatable: bool,
    binding: &Binding,
) -> Result<()> {
    writer.write_op(|db| {
        install_outbox(db)?;
        db.execute(
            "UPDATE outbox SET enqueued_at_ms=?,repeatable=?,binding=?
                    WHERE batch=? AND idempotency_key=? AND binding IS NULL",
            params![time, repeatable, encode(binding)?, batch, key],
        )?;
        Ok(())
    })
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(value).map_err(|_| Error::Format("Cannot encode outbox record"))
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid outbox record"))
}

/// One committed request and the latest attempt number, zero before reservation.
#[derive(Clone, Debug)]
pub struct Request {
    pub request_id: RequestId,
    pub sink_id: SinkId,
    pub payload_bytes: Vec<u8>,
    pub digest: [u8; 32],
    pub request_label: LabelClassId,
    pub principal: PrincipalId,
    pub binding: Binding,
    pub enqueued_at_ms: i64,
    pub expires_at_ms: i64,
    pub repeatable: bool,
    pub canceled: bool,
    pub state: State,
    pub attempt: u32,
    pub batch: u64,
}

impl Request {
    pub fn digest_matches(&self) -> bool {
        self.digest == <[u8; 32]>::from(Sha256::digest(&self.payload_bytes))
    }
}

/// The immutable authority and endpoint of one attempt.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Reservation {
    pub idempotency_key: RequestId,
    pub sink_id: SinkId,
    pub digest: [u8; 32],
    pub principal: [u8; 32],
    pub binding: Binding,
    pub reserved_at_ms: i64,
}

impl Request {
    fn reservation(&self, reserved_at_ms: i64) -> Reservation {
        Reservation {
            idempotency_key: self.request_id,
            sink_id: self.sink_id,
            digest: self.digest,
            principal: self.principal.0,
            binding: self.binding.clone(),
            reserved_at_ms,
        }
    }
}

/// A durable connector outcome. A retry always requires a fresh authorization.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Egress {
    pub response: OutboxResponse,
    pub recorded_at_ms: i64,
    pub retry: bool,
}

/// A response is a labeled argument of exactly one internal event.
#[derive(Clone, Debug)]
pub struct ResponseEvent {
    pub request_id: RequestId,
    pub ingress: u64,
    pub response: OutboxResponse,
    pub label: LabelClassId,
}

impl ResponseEvent {
    pub fn argument(&self) -> Result<LoggedArgument> {
        Ok(LoggedArgument {
            value: encode(&self.response)?,
            label: self.label,
        })
    }
}

/// Owns the space writer during dispatch and its independent restore journal.
pub struct Outbox {
    admission: EventAdmission<'static>,
    journal: Connection,
    needs_reopen: bool,
}

impl Outbox {
    /// Opens the journal under the same exclusive writer lock as the space.
    pub fn open(mut admission: EventAdmission<'static>) -> Result<Self> {
        let store = admission.store_mut();
        store.write(|w| w.write_op(install_outbox))?;
        let path = sidecar(store.path(), ".outbox");
        let identity = store.db().identity()?;
        let origin: [u8; 32] = Sha256::new()
            .chain_update(b"outbox journal origin")
            .chain_update(identity.instance_id)
            .finalize()
            .into();
        let initialized = !store
            .db()
            .query(
                "SELECT 1 FROM meta WHERE k='outbox_journal'",
                [],
                |_| Ok(()),
            )?
            .is_empty();
        let create = !initialized && identity.generation == 0;
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let journal = Connection::open_with_flags(path, flags)?;
        journal.execute_batch("PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;")?;
        if create {
            journal.execute_batch(
                "CREATE TABLE IF NOT EXISTS origin (singleton INTEGER PRIMARY KEY, id BLOB NOT NULL);
                 CREATE TABLE IF NOT EXISTS attempts (
                    request_id BLOB NOT NULL, attempt INTEGER NOT NULL, reservation BLOB NOT NULL,
                    PRIMARY KEY(request_id,attempt)) WITHOUT ROWID;
                 CREATE TABLE IF NOT EXISTS egress (
                    request_id BLOB NOT NULL, attempt INTEGER NOT NULL, outcome BLOB NOT NULL,
                    PRIMARY KEY(request_id,attempt)) WITHOUT ROWID;",
            )?;
            journal.execute("INSERT OR IGNORE INTO origin VALUES(1,?)", [origin])?;
        }
        if journal.query_row("SELECT id FROM origin WHERE singleton=1", [], |r| {
            r.get::<_, [u8; 32]>(0)
        })? != origin
        {
            return Err(Error::Format("Outbox journal belongs to another space"));
        }
        if !initialized {
            store.write(|w| {
                w.write_op(|db| {
                    db.execute("INSERT INTO meta VALUES('outbox_journal',?)", [origin])?;
                    Ok(())
                })
            })?;
        }
        let outbox = Self {
            admission,
            journal,
            needs_reopen: false,
        };
        outbox.repair_journal()?;
        Ok(outbox)
    }

    /// A writer stops on any unconfirmed sync. Only the last attempt or
    /// egress can be missing after a crash between the two syncs (SERVER-48).
    fn repair_journal(&self) -> Result<()> {
        let Some(head) = self
            .store()
            .db()
            .query("SELECT v FROM meta WHERE k='outbox_head'", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })?
            .pop()
        else {
            return Ok(());
        };
        let (id, number, egress): (RequestId, u32, bool) = decode(&head)?;
        let (source, target, insert) = if egress {
            (
                "SELECT outcome FROM outbox_egress WHERE request_id=? AND attempt=?",
                "SELECT outcome FROM egress WHERE request_id=? AND attempt=?",
                "INSERT INTO egress VALUES(?,?,?)",
            )
        } else {
            (
                "SELECT reservation FROM outbox_attempts WHERE request_id=? AND attempt=?",
                "SELECT reservation FROM attempts WHERE request_id=? AND attempt=?",
                "INSERT INTO attempts VALUES(?,?,?)",
            )
        };
        let bytes = self
            .store()
            .db()
            .query(source, params![id, number], |r| r.get::<_, Vec<u8>>(0))?
            .pop()
            .ok_or(Error::Format("Missing outbox journal head"))?;
        match self
            .journal
            .query_row(target, params![id, number], |r| r.get::<_, Vec<u8>>(0))
            .optional()?
        {
            Some(entry) if entry != bytes => Err(Error::Format("Conflicting outbox journal head")),
            Some(_) => Ok(()),
            None => {
                self.journal.execute(insert, params![id, number, bytes])?;
                Ok(())
            }
        }
    }

    pub fn store(&self) -> &Store {
        self.admission.store()
    }

    pub fn store_mut(&mut self) -> &mut Store {
        self.admission.store_mut()
    }

    pub fn into_store(self) -> Store {
        self.admission.into_store()
    }

    pub fn ready(&self) -> Result<Vec<RequestId>> {
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        self.store().db().query(
            "SELECT idempotency_key FROM outbox
            WHERE binding IS NOT NULL AND state IN (0,1,2) ORDER BY batch,idempotency_key",
            [],
            |r| r.get(0),
        )
    }

    pub fn fenced(&self) -> Result<Vec<RequestId>> {
        self.store().db().query(
            "SELECT idempotency_key FROM outbox WHERE state=? ORDER BY batch,idempotency_key",
            [State::Fenced as u8],
            |r| r.get(0),
        )
    }

    pub fn request(&self, id: RequestId) -> Result<Option<Request>> {
        let mut result = None;
        self.store().db().scan(
            "SELECT sink_id,payload_bytes,digest,request_label,principal,binding,
            enqueued_at_ms,expires_at_ms,repeatable,canceled,state,attempt,batch FROM outbox
            WHERE idempotency_key=? AND binding IS NOT NULL",
            [id],
            |r| {
                result = Some(Request {
                    request_id: id,
                    sink_id: r.get(0)?,
                    payload_bytes: r.get(1)?,
                    digest: r.get(2)?,
                    request_label: r.get(3)?,
                    principal: PrincipalId(r.get(4)?),
                    binding: decode(&r.get::<_, Vec<u8>>(5)?)?,
                    enqueued_at_ms: r.get(6)?,
                    expires_at_ms: r.get(7)?,
                    repeatable: r.get(8)?,
                    canceled: r.get(9)?,
                    state: State::decode(r.get(10)?)?,
                    attempt: r.get(11)?,
                    batch: r.get(12)?,
                });
                Ok(false)
            },
        )?;
        Ok(result)
    }

    /// Resolves the input of a queued response without overloading the
    /// handler's instance or owning row with the request identifier.
    pub fn response_for_ingress(&self, ingress: u64) -> Result<Option<ResponseEvent>> {
        let key = self
            .store()
            .db()
            .query(
                "SELECT request_id FROM outbox_responses WHERE ingress=?",
                [ingress as i64],
                |r| r.get(0),
            )?
            .pop();
        match key {
            Some(id) => self.response(id),
            None => Ok(None),
        }
    }

    pub fn response(&self, id: RequestId) -> Result<Option<ResponseEvent>> {
        let mut rows = self.store().db().query(
            "SELECT ingress,response,label FROM outbox_responses WHERE request_id=?",
            [id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get(2)?)),
        )?;
        rows.pop()
            .map(|(ingress, bytes, label)| {
                Ok(ResponseEvent {
                    request_id: id,
                    ingress: ingress as u64,
                    response: decode(&bytes)?,
                    label,
                })
            })
            .transpose()
    }

    pub fn cancel(&mut self, id: RequestId) -> Result<bool> {
        self.store_mut().write(|w| {
            w.write_op(|db| {
                let updated = db.execute(
                    "UPDATE outbox SET canceled=1
                     WHERE idempotency_key=? AND state IN (0,1) AND canceled=0",
                    [id],
                )?;
                Ok(updated == 1)
            })
        })
    }

    pub fn egress(&self, id: RequestId, attempt: u32) -> Result<Option<Egress>> {
        self.store()
            .db()
            .query(
                "SELECT outcome FROM outbox_egress WHERE request_id=? AND attempt=?",
                params![id, attempt],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    /// Commits the reservation in the space, then syncs its journal entry
    /// before releasing the request to the connector.
    pub fn reserve(&mut self, request: &Request, now: i64) -> Result<()> {
        let bytes = encode(&request.reservation(now))?;
        let attempt = request
            .attempt
            .checked_add(1)
            .ok_or(Error::Format("Attempt limit reached"))?;
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        self.needs_reopen = true;
        self.apply_reservation(request, attempt, &bytes)?;
        self.journal.execute(
            "INSERT INTO attempts VALUES(?,?,?)",
            params![request.request_id, attempt, bytes],
        )?;
        self.needs_reopen = false;
        Ok(())
    }

    fn apply_reservation(&mut self, request: &Request, attempt: u32, bytes: &[u8]) -> Result<()> {
        self.store_mut().write(|w| {
            w.write_op(|db| {
                if db.execute(
                    "UPDATE outbox SET state=1, attempt=? WHERE idempotency_key=? AND state=0 AND attempt=?",
                    params![attempt, request.request_id,request.attempt],
                )? != 1 {
                    return Err(Error::Format("Outbox request is no longer pending"));
                }
                db.execute("INSERT INTO outbox_attempts VALUES(?,?,?)",
                    params![request.request_id,attempt,bytes])?;
                db.execute("INSERT OR REPLACE INTO meta VALUES('outbox_head',?)",
                    [encode(&(request.request_id,attempt,false))?])?;
                Ok(())
            })
        })
    }

    /// Commits the outcome once, even if the response event needs recovery.
    pub fn record(&mut self, request: &Request, outcome: Egress) -> Result<()> {
        let bytes = encode(&outcome)?;
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        self.needs_reopen = true;
        self.apply_egress(request, &bytes, outcome.retry)?;
        self.journal.execute(
            "INSERT INTO egress VALUES(?,?,?)",
            params![request.request_id, request.attempt, bytes],
        )?;
        self.needs_reopen = false;
        Ok(())
    }

    fn apply_egress(&mut self, request: &Request, bytes: &[u8], retry: bool) -> Result<()> {
        self.store_mut().write(|w| {
            w.write_op(|db| {
                if db.execute(
                    "UPDATE outbox SET state=? WHERE idempotency_key=? AND state=1 AND attempt=?",
                    params![
                        if retry { State::Pending } else { State::Sent } as u8,
                        request.request_id,
                        request.attempt
                    ],
                )? != 1
                {
                    return Err(Error::Format("Outbox request has no open reservation"));
                }
                db.execute(
                    "INSERT INTO outbox_egress VALUES(?,?,?)",
                    params![request.request_id, request.attempt, bytes],
                )?;
                db.execute(
                    "INSERT OR REPLACE INTO meta VALUES('outbox_head',?)",
                    [encode(&(request.request_id, request.attempt, true))?],
                )?;
                Ok(())
            })
        })
    }

    /// Replays the missing suffix for a restored or newly replayed request.
    pub fn recover(&mut self, id: RequestId) -> Result<Request> {
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        let mut request = self.request(id)?.ok_or(Error::Format("Missing request"))?;
        while matches!(request.state, State::Pending | State::Reserved) {
            let pending = request.state == State::Pending;
            let number = request
                .attempt
                .checked_add(u32::from(pending))
                .ok_or(Error::Format("Attempt limit reached"))?;
            let row = self
                .journal
                .query_row(
                    "SELECT reservation,outcome FROM attempts LEFT JOIN egress USING(request_id,attempt)
                     WHERE request_id=? AND attempt=?",
                    params![id, number],
                    |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)),
                )
                .optional()?;
            let Some((reservation, outcome)) = row else {
                if pending {
                    break;
                }
                return Err(Error::Format("Missing journal reservation"));
            };
            let prior: Reservation = decode(&reservation)?;
            if request.reservation(prior.reserved_at_ms) != prior {
                return Err(Error::Format("Outbox reservation mismatch"));
            }
            if pending {
                self.apply_reservation(&request, number, &reservation)?;
                request.state = State::Reserved;
                request.attempt = number;
            }
            let Some(bytes) = outcome else {
                break;
            };
            let retry = decode::<Egress>(&bytes)?.retry;
            self.apply_egress(&request, &bytes, retry)?;
            request.state = if retry { State::Pending } else { State::Sent };
        }
        Ok(request)
    }

    /// Binds the stable response key to the space's numeric ingress allocation.
    /// The unique row, queue entry, and terminal transition share a transaction.
    pub fn settle(&mut self, request: &Request, response: OutboxResponse) -> Result<()> {
        let state = match (&response, request.state) {
            (OutboxResponse::Unknown, State::Reserved) => State::Fenced,
            (OutboxResponse::Error(Failure::Expired), State::Pending | State::Reserved) => {
                State::Expired
            }
            (OutboxResponse::Error(_), State::Pending | State::Reserved) => State::Canceled,
            (_, State::Sent) => State::Completed,
            _ => return Err(Error::Format("Invalid outbox transition")),
        };
        let stamp = request.binding.response_label.clone();
        let shape = commonfabric_core_kernel::FactoredLabel::try_from(stamp.clone())
            .map_err(|_| Error::Format("Invalid sink label"))?;
        let mut labels = LabelStore::load_for_writer(self.store())
            .map_err(|_| Error::Format("Cannot resolve sink label"))?;
        let label = match labels.find_class(&shape) {
            Some(id) => id,
            None => labels
                .write(self.store_mut(), |tx| tx.intern_class(stamp))
                .map_err(|_| Error::Format("Cannot store sink label"))?,
        };
        let event = self.admission.reserve_internal(
            request.principal,
            EventTarget {
                instance: request.binding.instance,
                handler: request.binding.handler,
                owning_row: request.binding.owning_row,
            },
        )?;
        self.store_mut().write(|w| {
            w.write_op(|db| {
                let changed = db.execute(
                    "UPDATE outbox SET state=? WHERE idempotency_key=?
                     AND state=? AND attempt=? AND state IN (0,1,2)",
                    params![
                        state as u8,
                        request.request_id,
                        request.state as u8,
                        request.attempt
                    ],
                )?;
                if changed != 1 {
                    return Err(Error::Format("Stale outbox response"));
                }
                db.execute(
                    "INSERT INTO outbox_responses VALUES(?,?,?,?)",
                    params![
                        request.request_id,
                        event.ingress() as i64,
                        encode(&response)?,
                        label
                    ],
                )?;
                Ok(())
            })?;
            enqueue_internal(w, &event, Some(request.batch))
        })
    }
}
