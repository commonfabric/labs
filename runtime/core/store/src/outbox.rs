//! Durable effect attempts, create-only egress, and response inputs (EFFECT-11).

use commonfabric_core_kernel::{FactoredLabel, Label};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    LabelClassId,
    binding::{Error, ReadOnlyDb, Result, Snapshot, Store, Writer},
    events::{EventAdmission, EventTarget, PrincipalId, enqueue_internal},
    labels::LabelStore,
    log::LoggedArgument,
    schema::install_outbox,
    sequencer::{BatchLimits, queued_len},
};

/// The largest response that can reach its handler. Its event takes a batch,
/// and no batch above the limit commits.
pub fn largest_response() -> usize {
    // From 64 KiB on, the encoding adds the same number of bytes to each.
    let response = OutboxResponse::Ok(vec![0; 1 << 16]);
    let target = EventTarget {
        instance: [0; 32],
        handler: 0,
        owning_row: Some([0; 32]),
    };
    let argument = LoggedArgument {
        value: encode(&response).expect("a response of bytes"),
        label: 0,
    };
    let event = queued_len(target.encode().len(), None, None, &[argument]);
    BatchLimits::default().max_bytes - (event - (1 << 16))
}

/// Reports unfinished deliveries or responses without installing a dispatcher.
pub fn has_pending(store: &Store) -> Result<bool> {
    let db = store.db();
    if !installed(&db)? {
        return Ok(false);
    }
    Ok(!db
        .query(
            "SELECT 1 FROM outbox WHERE binding IS NOT NULL AND state IN (0,1,2)
        UNION ALL SELECT 1 FROM events WHERE outcome IS NULL AND retry_key IS NULL LIMIT 1",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

/// How many batches one call of [`oldest_unanswered`] examines for each state
/// of a request.
const EXAMINED_BATCHES: usize = 64;

/// Finds the oldest batch that sent a request whose answer is not applied.
/// Applying the answer reads the request's origin from the log, so history
/// keeps this batch until the request expires. A batch below the history
/// floor is gone already.
///
/// The result can be earlier than that batch: behind many batches whose
/// requests have all expired, it is the last one examined. History then moves
/// up to it, and a later call looks further.
pub fn oldest_unanswered(snapshot: &Snapshot<'_>, now_ms: i64) -> Result<Option<u64>> {
    let db = snapshot.db().read_only();
    if !installed(&db)? {
        return Ok(None);
    }
    let floor = crate::log::history_floor(snapshot)?;
    let first = |sql: &str| {
        let batches = db.query(sql, params![floor, EXAMINED_BATCHES], |row| {
            Ok((row.get::<_, u64>(0)?, row.get::<_, i64>(1)?))
        })?;
        let waiting = batches.iter().find(|(_, expires)| *expires > now_ms);
        Ok::<_, Error>(
            waiting
                .or_else(|| batches.get(EXAMINED_BATCHES - 1))
                .map(|&(batch, _)| batch),
        )
    };
    let mut oldest = first(
        "SELECT e.batch, MAX(o.expires_at_ms) FROM events e INDEXED BY waiting_batch
            CROSS JOIN outbox_responses r ON r.ingress=e.ingress
            CROSS JOIN outbox o ON o.idempotency_key=r.request_id
         WHERE e.outcome IS NULL AND e.batch>=?1
         GROUP BY e.batch ORDER BY e.batch LIMIT ?2",
    )?;
    for state in [State::Pending, State::Reserved, State::Sent] {
        let batch = first(&format!(
            "SELECT batch, MAX(expires_at_ms) FROM outbox INDEXED BY outbox_ready
             WHERE binding IS NOT NULL AND state={} AND batch>=?1
             GROUP BY batch ORDER BY batch LIMIT ?2",
            state as u8
        ))?;
        oldest = oldest.into_iter().chain(batch).min();
    }
    Ok(oldest)
}

fn installed(db: &ReadOnlyDb<'_>) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='index' AND name='outbox_ready'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

// A queue can first appear during an epoch claim or a dispatcher upgrade.
// Install its provenance trigger in that transaction, before the first effect.
pub(crate) fn ensure_queue(db: &crate::binding::Database) -> Result<()> {
    if db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='outbox'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        db.batch(QUEUE)?;
        if !db
            .query(
                "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='outbox_origins'",
                [],
                |_| Ok(()),
            )?
            .is_empty()
        {
            db.batch(crate::binding::EFFECT_ORIGINS)?;
        }
    }
    Ok(())
}

const QUEUE: &str = "
CREATE TABLE IF NOT EXISTS outbox (
    idempotency_key BLOB PRIMARY KEY, batch INTEGER NOT NULL, sink BLOB NOT NULL,
    payload BLOB NOT NULL, digest BLOB NOT NULL, label INTEGER NOT NULL,
    principal BLOB NOT NULL, expires_at_ms INTEGER NOT NULL,
    state INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;";

pub(crate) const SCHEMA: &str = "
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

/// How the answer is stored, captured from the accepted event.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(into = "StoredBinding")]
pub struct Binding {
    pub idempotent: bool,

    /// The readers and the evidence of the answer, without a rule of the request
    /// that releases it. Only the queue of an agent uses these readers, and a
    /// server loads no value with such a rule for a handler or a page. The answer
    /// itself gets the label of the request.
    pub response_label: Label,

    /// The role for a handler's answer. Without one, a page needs a reader
    /// and other requests need a writer.
    #[serde(default)]
    pub response_role: Option<crate::schema::Role>,

    /// The plan that `handler` belongs to, if another instance than the event's
    /// target made the request. Otherwise the event states it.
    #[serde(default)]
    pub plan: Option<[u8; 32]>,

    pub instance: [u8; 32],
    pub handler: u32,
    pub owning_row: Option<[u8; 32]>,
}

/// Servers without services by name cannot read a request without the field
/// `grant`, and then do not send the other requests of the space either. With the
/// field they answer this one with `Destination`, because they do not know its
/// service.
#[derive(Serialize)]
struct StoredBinding {
    grant: [u8; 32],
    idempotent: bool,
    response_label: Label,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_role: Option<crate::schema::Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan: Option<[u8; 32]>,
    instance: [u8; 32],
    handler: u32,
    owning_row: Option<[u8; 32]>,
}

impl From<Binding> for StoredBinding {
    fn from(binding: Binding) -> Self {
        Self {
            grant: [0; 32],
            idempotent: binding.idempotent,
            response_label: binding.response_label,
            response_role: binding.response_role,
            plan: binding.plan,
            instance: binding.instance,
            handler: binding.handler,
            owning_row: binding.owning_row,
        }
    }
}

/// An answer keeps the request's release rules, the service's evidence and
/// every restriction on readers that the binding and the request impose.
fn answer_label(labels: &LabelStore, request: &Request) -> Option<FactoredLabel> {
    let asked = labels.label(request.request_label)?;
    let asked = labels.dictionary().resolve(asked).ok()?;
    let mut plain = request.binding.response_label.clone();
    if plain.confidentiality != asked.confidentiality() {
        plain
            .confidentiality
            .extend_from_slice(asked.confidentiality());
    }
    FactoredLabel::new(plain, asked.exchange_units().to_vec()).ok()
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
        let changed = db.execute(
            "UPDATE outbox SET enqueued_at_ms=?,repeatable=?,binding=?
                    WHERE batch=? AND idempotency_key=? AND binding IS NULL",
            params![time, repeatable, encode(binding)?, batch, key],
        )?;
        if changed != 1 {
            return Err(Error::Format("Missing committed outbox entry"));
        }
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

impl Egress {
    /// What is left of this record once its request was removed.
    fn emptied(&self) -> Self {
        Self {
            response: REMOVED,
            ..self.clone()
        }
    }
}

/// The stored answer to a request that its person removed.
const REMOVED: OutboxResponse = OutboxResponse::Error(Failure::Canceled);

/// Deletes what a request says and what answered it. The keys, the times and
/// the labels stay.
pub(crate) fn empty(db: &crate::binding::Database, id: RequestId) -> Result<()> {
    db.execute(
        "UPDATE outbox SET payload=x'' WHERE idempotency_key=?",
        [id],
    )?;
    db.execute(
        "UPDATE outbox_responses SET response=? WHERE request_id=?",
        params![encode(&REMOVED)?, id],
    )?;
    let outcomes = db.query(
        "SELECT attempt,outcome FROM outbox_egress WHERE request_id=?",
        [id],
        |r| Ok((r.get::<_, u32>(0)?, r.get::<_, Vec<u8>>(1)?)),
    )?;
    for (attempt, outcome) in outcomes {
        db.execute(
            "UPDATE outbox_egress SET outcome=? WHERE request_id=? AND attempt=?",
            params![encode(&decode::<Egress>(&outcome)?.emptied())?, id, attempt],
        )?;
    }
    Ok(())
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

/// Reservation and optional egress for the directory's restore journal.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub number: u32,
    pub reservation: Reservation,
    pub egress: Option<Egress>,
}

impl Attempt {
    /// Whether two records of an attempt name the same end. The space forgets
    /// the answer of a request that was removed, and the restore journal keeps
    /// it until its own retention ends.
    pub fn agrees(&self, other: &Self) -> bool {
        self.number == other.number
            && self.reservation == other.reservation
            && match (&self.egress, &other.egress) {
                (Some(a), Some(b)) => a == b || a.emptied() == *b || b.emptied() == *a,
                (a, b) => a == b,
            }
    }
}

/// The requests that have ended and whose time was over at a given moment.
const OVER: &str = "SELECT idempotency_key FROM outbox
    WHERE state NOT IN (0,1,2) AND expires_at_ms<=?";

/// Names the attempts that the space holds, in their order. It leaves out the
/// requests that have ended and expired by `over`.
pub fn attempts(store: &Store, over: i64) -> Result<Vec<(RequestId, u32)>> {
    if !dispatches(store)? {
        return Ok(vec![]);
    }
    store.db().query(
        &format!(
            "SELECT request_id,attempt FROM outbox_attempts WHERE request_id NOT IN ({OVER})
             ORDER BY request_id,attempt"
        ),
        [over],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

/// How many [`attempts`] there are, and how many of them have an end.
pub fn count_attempts(store: &Store, over: i64) -> Result<[u64; 2]> {
    if !dispatches(store)? {
        return Ok([0, 0]);
    }
    let count = |table: &str| {
        let rows = format!("SELECT count(*) FROM {table} WHERE request_id NOT IN ({OVER})");
        let counts = store.db().query(&rows, [over], |r| r.get(0))?;
        Result::Ok(counts.into_iter().next().unwrap_or_default())
    };
    Ok([count("outbox_attempts")?, count("outbox_egress")?])
}

/// When a request was made and when it expires. None for a request that has
/// not ended or that the space does not hold.
pub fn ended(store: &Store, id: RequestId) -> Result<Option<[i64; 2]>> {
    let found = store.db().query(
        "SELECT enqueued_at_ms,expires_at_ms FROM outbox
         WHERE idempotency_key=? AND state NOT IN (0,1,2)",
        [id],
        |r| Ok([r.get(0)?, r.get(1)?]),
    )?;
    Ok(found.into_iter().next())
}

/// Whether the space has the tables for its attempts. The first request
/// installs them, and so does the first dispatcher.
pub fn dispatches(store: &Store) -> Result<bool> {
    let tables = store.db().query(
        "SELECT 1 FROM sqlite_schema WHERE type='table'
            AND name IN ('outbox_attempts','outbox_egress')",
        [],
        |_| Ok(()),
    )?;
    Ok(tables.len() == 2)
}

pub fn attempt(store: &Store, id: RequestId, number: u32) -> Result<Option<Attempt>> {
    let bytes = store
        .db()
        .query(
            "SELECT reservation FROM outbox_attempts WHERE request_id=? AND attempt=?",
            params![id, number],
            |r| r.get::<_, Vec<u8>>(0),
        )?
        .pop();
    bytes
        .map(|bytes| {
            Ok(Attempt {
                number,
                reservation: decode(&bytes)?,
                egress: egress(store, id, number)?,
            })
        })
        .transpose()
}

fn response(store: &Store, id: RequestId) -> Result<Option<ResponseEvent>> {
    let mut rows = store.db().query(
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

fn egress(store: &Store, id: RequestId, attempt: u32) -> Result<Option<Egress>> {
    store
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

/// Owns the space writer during dispatch.
pub struct Outbox {
    admission: EventAdmission<'static>,
    needs_reopen: bool,
}

impl Outbox {
    /// Installs the dispatch tables under the space writer lock.
    pub fn open(mut admission: EventAdmission<'static>) -> Result<Self> {
        let installed = admission.store().read(|s| {
            s.db().query(
                "SELECT 1 WHERE
            (SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
                ('outbox','outbox_attempts','outbox_egress','outbox_responses')) = 4
            AND EXISTS (SELECT 1 FROM sqlite_schema WHERE type='index'
                AND name='outbox_ready' AND tbl_name='outbox')
            AND (SELECT count(*) FROM pragma_table_xinfo('outbox') WHERE name IN
                ('request_id','sink_id','payload_bytes','request_label','enqueued_at_ms',
                 'repeatable','canceled','binding','attempt')) = 9",
                [],
                |_| Ok(()),
            )
        })?;
        if installed.is_empty() {
            admission
                .store_mut()
                .write(|w| w.write_op(install_outbox))?;
        }
        Ok(Self {
            admission,
            needs_reopen: false,
        })
    }

    /// Replaces the suspended writer and its stale ingress block before
    /// any new admission. Recovering attempts here would fence live sends.
    pub fn resume(&mut self, admission: EventAdmission<'static>) -> Store {
        std::mem::replace(&mut self.admission, admission).into_store()
    }

    /// External events and connector responses must share one ingress allocator.
    pub fn admission_mut(&mut self) -> &mut EventAdmission<'static> {
        &mut self.admission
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
        let ready = self.ready_sinks()?;
        Ok(ready.into_iter().map(|(id, _)| id).collect())
    }

    /// The ready requests with their sinks. A caller can pass over the requests
    /// of another sink without loading their payloads.
    pub fn ready_sinks(&self) -> Result<Vec<(RequestId, SinkId)>> {
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        self.store().db().query(
            "SELECT idempotency_key,sink_id FROM outbox
            WHERE binding IS NOT NULL AND state IN (0,1,2) ORDER BY batch,idempotency_key",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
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
        Self::lookup(self.store(), id)
    }

    /// Reads a request during a writer turn without opening a second dispatcher.
    pub fn lookup(store: &Store, id: RequestId) -> Result<Option<Request>> {
        Self::read_request(&store.db(), id)
    }

    /// Reads the request at the same position as its lease and labels.
    pub fn at(snapshot: &Snapshot<'_>, id: RequestId) -> Result<Option<Request>> {
        Self::read_request(&snapshot.db().read_only(), id)
    }

    fn read_request(db: &ReadOnlyDb<'_>, id: RequestId) -> Result<Option<Request>> {
        let mut result = None;
        db.scan(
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
        Self::lookup_response(self.store(), ingress)
    }

    /// Does the same during a writer turn without opening a second dispatcher.
    pub fn lookup_response(store: &Store, ingress: u64) -> Result<Option<ResponseEvent>> {
        let key = store
            .db()
            .query(
                "SELECT request_id FROM outbox_responses WHERE ingress=?",
                [ingress as i64],
                |r| r.get(0),
            )?
            .pop();
        match key {
            Some(id) => response(store, id),
            None => Ok(None),
        }
    }

    pub fn response(&self, id: RequestId) -> Result<Option<ResponseEvent>> {
        response(self.store(), id)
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
        egress(self.store(), id, attempt)
    }

    fn finish_write(&mut self, result: Result<()>) -> Result<()> {
        if matches!(
            result,
            Err(Error::Sqlite(_)
                | Error::Io(_)
                | Error::WritePoisoned
                | Error::CommitOutcomeIndeterminate)
        ) {
            self.needs_reopen = true;
        }
        result
    }

    /// Commits the reservation with the state transition to reserved.
    pub fn reserve(&mut self, request: &Request, now: i64) -> Result<()> {
        let bytes = encode(&request.reservation(now))?;
        let attempt = request
            .attempt
            .checked_add(1)
            .ok_or(Error::Format("Attempt limit reached"))?;
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        let result = self.apply_reservation(request, attempt, &bytes);
        self.finish_write(result)
    }

    fn apply_reservation(&mut self, request: &Request, attempt: u32, bytes: &[u8]) -> Result<()> {
        // The row holds the payload, and a longer attempt number moves it.
        self.store_mut().write_batch(|w| {
            w.write_op(|db| {
                if db.execute(
                    "UPDATE outbox SET state=1, attempt=? WHERE idempotency_key=? AND state=0 AND attempt=?",
                    params![attempt, request.request_id,request.attempt],
                )? != 1 {
                    return Err(Error::Format("Outbox request is no longer pending"));
                }
                db.execute("INSERT INTO outbox_attempts VALUES(?,?,?)",
                    params![request.request_id,attempt,bytes])?;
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
        let result = self.apply_egress(request, &bytes, outcome.retry);
        self.finish_write(result)
    }

    fn apply_egress(&mut self, request: &Request, bytes: &[u8], retry: bool) -> Result<()> {
        // A response can be as large as the batch that delivers it.
        self.store_mut().write_batch(|w| {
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
                Ok(())
            })
        })
    }

    /// Reads the synced attempt and any outcome for directory replication.
    pub fn attempt(&self, id: RequestId, number: u32) -> Result<Option<Attempt>> {
        attempt(self.store(), id, number)
    }

    /// Reconciles one trusted directory record, in attempt order, before
    /// dispatch resumes. A stop between writes leaves a reserved request.
    pub fn restore_attempt(&mut self, record: &Attempt) -> Result<()> {
        let id = record.reservation.idempotency_key;
        let request = self.recover(id)?;
        if request.reservation(record.reservation.reserved_at_ms) != record.reservation {
            return Err(Error::Format("Outbox reservation mismatch"));
        }
        if let Some(existing) = self.attempt(id, record.number)? {
            if existing.reservation != record.reservation
                || (existing.egress.is_some()
                    && record.egress.is_some()
                    && !existing.agrees(record))
            {
                return Err(Error::Format("Conflicting outbox history"));
            }
            if existing.egress.is_some() {
                return Ok(());
            }
        } else {
            if request.attempt.checked_add(1) != Some(record.number) {
                return Err(Error::Format("Gap in outbox attempts"));
            }
            self.reserve(&request, record.reservation.reserved_at_ms)?;
        }
        if let Some(egress) = &record.egress {
            let request = self.recover(id)?;
            if request.attempt != record.number {
                return Err(Error::Format("Stale outbox attempt"));
            }
            self.record(&request, egress.clone())?;
        }
        Ok(())
    }

    /// Checks that the latest reservation belongs to this request before dispatch.
    pub fn recover(&mut self, id: RequestId) -> Result<Request> {
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        let request = self.request(id)?.ok_or(Error::Format("Missing request"))?;
        if request.attempt > 0 {
            let attempt = self
                .attempt(id, request.attempt)?
                .ok_or(Error::Format("Missing reservation"))?;
            if request.reservation(attempt.reservation.reserved_at_ms) != attempt.reservation {
                return Err(Error::Format("Outbox reservation mismatch"));
            }
        }
        Ok(request)
    }

    /// Binds the stable response key to the space's numeric ingress allocation.
    /// The unique row, queue entry, and terminal transition share a transaction.
    pub fn settle(&mut self, request: &Request, response: OutboxResponse) -> Result<()> {
        if self.needs_reopen {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        let result = self.apply_response(request, response);
        self.finish_write(result)
    }

    fn apply_response(&mut self, request: &Request, response: OutboxResponse) -> Result<()> {
        let state = match (&response, request.state) {
            (OutboxResponse::Unknown, State::Reserved) => State::Fenced,
            (OutboxResponse::Error(Failure::Expired), State::Pending | State::Reserved) => {
                State::Expired
            }
            (OutboxResponse::Error(_), State::Pending | State::Reserved) => State::Canceled,
            (_, State::Sent) => State::Completed,
            _ => return Err(Error::Format("Invalid outbox transition")),
        };
        let mut labels = LabelStore::load_for_writer(self.store())
            .map_err(|_| Error::Format("Cannot resolve sink label"))?;
        let shape = answer_label(&labels, request).ok_or(Error::Format("Invalid sink label"))?;
        let label = match labels.find_class(&shape) {
            Some(id) => id,
            None => labels
                .write(self.store_mut(), |tx| tx.intern_class_shape(&shape))
                .map_err(|error| match error {
                    crate::labels::Error::Binding(error) => error,
                    _ => Error::Format("Cannot store sink label"),
                })?,
        };
        let event = self.admission.reserve_internal(
            request.principal,
            EventTarget {
                instance: request.binding.instance,
                handler: request.binding.handler,
                owning_row: request.binding.owning_row,
            },
        )?;
        self.store_mut().write_batch(|w| {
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

#[test]
fn reopening_an_installed_outbox_needs_no_writer_transaction() -> Result<()> {
    let open = |store| EventAdmission::open(store, Default::default(), 0, |_| Ok(()));
    let first = Outbox::open(open(Store::open_in_memory()?)?)?;
    let admission = open(first.into_store())?;
    admission.store().take_work();
    let second = Outbox::open(admission)?;
    let work = second.store().take_work();
    assert_eq!((work.transactions, work.syncs), (0, 0));
    Ok(())
}

#[test]
fn a_batch_carries_the_largest_response_and_no_larger_one() -> Result<()> {
    use crate::{
        log::EventOutcome,
        sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    };
    for (size, fits) in [(0, true), (1, false)] {
        let mut store = Store::open_in_memory()?;
        let target = EventTarget {
            instance: [1; 32],
            handler: 1,
            owning_row: Some([2; 32]),
        };
        let event = QueuedEvent {
            ingress: 1,
            principal: [3; 32],
            target: target.encode(),
            retry_key: None,
            plan_hash: [4; 32],
            arguments: vec![LoggedArgument {
                value: encode(&OutboxResponse::Ok(vec![0; largest_response() + size]))?,
                label: 0,
            }],
            evidence: None,
            admitted_at_ms: 1000,
            random_seed: [5; 32],
            provenance: None,
        };
        let result = Sequencer::open(&mut store, BatchLimits::default())?.submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
            },
            BatchOptions::default(),
        );
        assert_eq!(result.is_ok(), fits, "{:?}", result.err());
    }
    Ok(())
}

/// The binding is stored with the request, with each reservation, and with each
/// attempt in the restore journal.
#[test]
fn an_older_server_reads_a_stored_binding() -> Result<()> {
    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Older {
        grant: [u8; 32],
        idempotent: bool,
        response_label: Label,
        instance: [u8; 32],
        handler: u32,
        owning_row: Option<[u8; 32]>,
    }
    #[derive(Deserialize)]
    struct Reserved {
        binding: Older,
    }
    #[derive(Deserialize)]
    struct Attempted {
        reservation: Reserved,
    }

    let binding = Binding {
        idempotent: true,
        response_role: None,
        plan: None,
        response_label: Label::default(),
        instance: [1; 32],
        handler: 2,
        owning_row: Some([3; 32]),
    };
    let expected = Older {
        grant: [0; 32],
        idempotent: true,
        response_label: Label::default(),
        instance: [1; 32],
        handler: 2,
        owning_row: Some([3; 32]),
    };
    let reservation = Reservation {
        idempotency_key: [4; 32],
        sink_id: [5; 32],
        digest: [6; 32],
        principal: [7; 32],
        binding: binding.clone(),
        reserved_at_ms: 8,
    };
    let attempt = Attempt {
        number: 1,
        reservation: reservation.clone(),
        egress: None,
    };
    assert_eq!(decode::<Older>(&encode(&binding)?)?, expected);
    assert_eq!(
        decode::<Reserved>(&encode(&reservation)?)?.binding,
        expected
    );
    let journal = decode::<Attempted>(&encode(&attempt)?)?;
    assert_eq!(journal.reservation.binding, expected);
    assert_eq!(decode::<Attempt>(&encode(&attempt)?)?, attempt);
    Ok(())
}

/// The directory's journal gives a restored space the attempts that it forgot.
/// It refuses a record that does not follow from what the space holds.
#[test]
fn the_restore_journal_gives_a_request_its_attempts_again() -> Result<()> {
    let id: RequestId = [4; 32];
    let binding = Binding {
        idempotent: true,
        response_role: None,
        plan: None,
        response_label: Default::default(),
        instance: [8; 32],
        handler: 1,
        owning_row: None,
    };
    let store = Store::open_in_memory()?;
    let admission = EventAdmission::open(store, Default::default(), 0, |_| Ok(()))?;
    let mut outbox = Outbox::open(admission)?;
    outbox.store_mut().write(|w| {
        w.write_op(|db| {
            db.execute(
                "INSERT INTO outbox(idempotency_key,batch,sink,payload,digest,label,
                    principal,enqueued_at_ms,expires_at_ms,repeatable,state,binding)
                 VALUES(?,1,?,?,?,0,?,500,9000,0,0,?)",
                params![
                    id,
                    [5u8; 32],
                    b"words",
                    [6u8; 32],
                    [1u8; 32],
                    encode(&binding)?
                ],
            )
        })
    })?;
    let record = |number, response: Option<OutboxResponse>| Attempt {
        number,
        reservation: Reservation {
            idempotency_key: id,
            sink_id: [5; 32],
            digest: [6; 32],
            principal: [1; 32],
            binding: binding.clone(),
            reserved_at_ms: 1000,
        },
        egress: response.map(|response| Egress {
            retry: response == OutboxResponse::Error(Failure::Timeout),
            response,
            recorded_at_ms: 2000,
        }),
    };
    let refused = |outbox: &mut Outbox, record: &Attempt, why: &str| {
        let result = outbox.restore_attempt(record);
        assert!(
            matches!(&result, Err(Error::Format(found)) if *found == why),
            "{why}: {result:?}"
        );
    };

    refused(&mut outbox, &record(2, None), "Gap in outbox attempts");
    let mut foreign = record(1, None);
    foreign.reservation.digest = [9; 32];
    refused(&mut outbox, &foreign, "Outbox reservation mismatch");
    foreign.reservation.idempotency_key = [3; 32];
    refused(&mut outbox, &foreign, "Missing request");

    // The first attempt ended with a retry, and the second one was open.
    let first = record(1, Some(OutboxResponse::Error(Failure::Timeout)));
    outbox.restore_attempt(&first)?;
    outbox.restore_attempt(&record(2, None))?;
    let request = outbox.recover(id)?;
    assert_eq!((request.state, request.attempt), (State::Reserved, 2));

    let done = record(2, Some(OutboxResponse::Ok(b"done".to_vec())));
    let other = record(2, Some(OutboxResponse::Ok(b"other".to_vec())));
    for again in [&done, &done, &record(2, None), &first] {
        outbox.restore_attempt(again)?;
    }
    assert_eq!(outbox.recover(id)?.state, State::Sent);
    refused(&mut outbox, &other, "Conflicting outbox history");
    let mut later = done.clone();
    later.reservation.reserved_at_ms = 1001;
    refused(&mut outbox, &later, "Conflicting outbox history");
    assert_eq!(outbox.attempt(id, 2)?.as_ref(), Some(&done));

    // The journal keeps the answer of a removed request for some time. It does
    // not bring the answer back into the space.
    outbox
        .store_mut()
        .write(|w| w.write_op(|db| empty(db, id)))?;
    outbox.restore_attempt(&done)?;
    let kept = outbox.attempt(id, 2)?.and_then(|attempt| attempt.egress);
    assert_eq!(kept.map(|egress| egress.response), Some(REMOVED));
    Ok(())
}
