//! One connection of the control protocol: requests in, and responses,
//! events, and notices out, one JSON object per line or WebSocket message (RUN-6 to RUN-12).
//!
//! What a connection can make the process hold is bounded:
//!
//! - a line is at most [`LINE_BYTES`], and at most [`FIRST_LINE_BYTES`]
//!   until the connection has presented the secret;
//! - the bytes of a file that follow a `file.put` request are at most
//!   [`FILE_BYTES`], and a request holds them until the file is stored, so at
//!   most [`REQUESTS`] of them and the one being read are held at a time;
//! - at most [`REQUESTS`] of its requests are handled at a time, and the
//!   next line is not read while that many are;
//! - at most [`FOLLOWS`] of its follows go on at a time;
//! - at most [`QUEUED_BYTES`] wait to be written. A follow or a request
//!   whose message has no room waits, so a caller that reads slowly slows
//!   its own connection and no run.
//!
//! The requests that name one session are handled in the order they arrived.
//! Requests of different sessions are handled at the same time.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use harness_records::{
    Call, CallError, Class, ConnectParams, ConnectResult, Digest, EventFrame, EventsFollowParams,
    EventsFollowResult, EventsStopParams, EventsStopResult, KeyedSession, Label, LoopClass,
    Message, NoticeFrame, ProtocolError, Request, RequestId, Response, SessionId,
    SessionListResult, SessionResult,
};
use serde::Serialize;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::JoinHandle,
};

use crate::{
    service::{Grant, PAGE, Service, caller, child_session, no_session, sent},
    unread,
};

/// The greatest size of a line.
pub const LINE_BYTES: usize = 32 * 1024 * 1024;

/// The greatest size of the bytes that follow a `file.put` request.
pub const FILE_BYTES: usize = 32 * 1024 * 1024;

/// The greatest size of the first line of a connection that has to present
/// the secret.
pub const FIRST_LINE_BYTES: usize = 64 * 1024;

/// How many requests of one connection are handled at a time.
pub const REQUESTS: usize = 32;

/// How many follows one connection has at a time.
pub const FOLLOWS: usize = 64;

/// How many bytes of messages wait to be written to one connection.
pub const QUEUED_BYTES: usize = 4 * 1024 * 1024;

/// How long a connection that has to present the secret may take to do it.
pub(crate) const FIRST_LINE_WAIT: Duration = Duration::from_secs(10);

/// What a message in the queue counts for beside its bytes.
const MESSAGE_COST: usize = 256;

/// What a connection has to present, and what it may do then.
#[derive(Clone)]
pub enum Admission {
    /// Nothing: the connection's caller is the process that started the
    /// harness (RUN-12).
    Trusted(Grant),
    /// The secret of one entry, with its first request. Each entry is here
    /// as the digest of its secret and what a connection that presents it
    /// may do.
    Secret(Arc<[(Digest, Grant)]>),
}

/// How a connection is served.
#[derive(Clone)]
pub struct Access {
    /// What it has to present, and what it may do.
    pub admission: Admission,
    /// The faults of this build's connections.
    #[cfg(feature = "faults")]
    pub faults: crate::faults::Faults,
}

/// The place of the entry whose secret `presented` is. The digests are
/// compared whole, and each entry's is compared, so the time this takes says
/// nothing of a secret or of which entry has it.
fn entry_of(entries: &[(Digest, Grant)], presented: &str) -> Option<usize> {
    let presented = Digest::of(presented.as_bytes()).to_bytes();
    let mut found = None;
    for (place, (digest, _)) in entries.iter().enumerate() {
        let difference = digest
            .to_bytes()
            .iter()
            .zip(&presented)
            .fold(0, |difference, (a, b)| difference | (a ^ b));
        if difference == 0 {
            found = Some(place);
        }
    }
    found
}

/// The messages of a connection on their way out.
#[derive(Clone)]
struct Outbound {
    queue: mpsc::UnboundedSender<(Vec<u8>, OwnedSemaphorePermit)>,
    room: Arc<Semaphore>,
}

/// The connection's reader is gone.
struct Gone;

/// Counts the bytes that are written to it, and keeps none.
struct Counted(usize);

impl std::io::Write for Counted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The size of `value` as JSON.
fn encoded(value: &impl Serialize) -> Result<usize, serde_json::Error> {
    let mut counted = Counted(0);
    serde_json::to_writer(&mut counted, value)?;
    Ok(counted.0)
}

impl Outbound {
    /// Waits until `bytes` more may wait to be written. More than the whole
    /// bound waits until nothing else does, and is then written alone.
    async fn room(&self, bytes: usize) -> Result<OwnedSemaphorePermit, Gone> {
        let cost = (bytes + MESSAGE_COST).min(QUEUED_BYTES) as u32;
        let room = self.room.clone().acquire_many_owned(cost).await;
        room.map_err(|_| Gone)
    }

    /// Puts a message in the queue once there is room for it, then runs
    /// `sent` before anything else can be put there. The message is encoded
    /// when it has its room, so those that wait hold no second copy.
    async fn send_then(&self, message: &Message, sent: impl FnOnce()) -> Result<(), Gone> {
        let room = self.room(encoded(message).map_err(|_| Gone)?).await?;
        self.put(message, room)?;
        sent();
        Ok(())
    }

    fn put(&self, message: &Message, room: OwnedSemaphorePermit) -> Result<(), Gone> {
        let line = serde_json::to_vec(message).map_err(|_| Gone)?;
        self.queue.send((line, room)).map_err(|_| Gone)
    }

    async fn send(&self, message: &Message) -> Result<(), Gone> {
        self.send_then(message, || {}).await
    }

    async fn respond<T: Serialize>(&self, id: RequestId, result: Result<T, ProtocolError>) {
        // A caller that is gone is told nothing.
        let _ = self.answer(id, result).await;
    }

    async fn answer<T: Serialize>(
        &self,
        id: RequestId,
        result: Result<T, ProtocolError>,
    ) -> Result<(), Gone> {
        // The response holds the result's text, so it is made when there is
        // room for it. Its other members are the identifier and their names.
        let bytes = match &result {
            Ok(result) => encoded(result).unwrap_or(0),
            Err(error) => encoded(error).unwrap_or(0),
        };
        let room = self.room(bytes + id.as_str().len() + MESSAGE_COST).await?;
        let response = match result {
            Ok(result) => Response::result(id.clone(), &result).unwrap_or_else(|_| {
                Response::error(
                    id,
                    caller(Class::fault(), "The result could not be encoded."),
                )
            }),
            Err(error) => Response::error(id, error),
        };
        self.put(&Message::Response(response), room)
    }
}

async fn write(
    mut writer: impl Output,
    mut queue: mpsc::UnboundedReceiver<(Vec<u8>, OwnedSemaphorePermit)>,
    room: Arc<Semaphore>,
) {
    while let Some((line, held)) = queue.recv().await {
        if !writer.send(line).await {
            break;
        }
        drop(held);
    }
    // Whoever waits for room in the queue of a connection that has ended
    // stops waiting.
    room.close();
}

/// What became of a wait for the next line.
pub(crate) enum Line {
    /// A line, without its end.
    Read(Vec<u8>),
    /// The input has ended.
    Ended,
    /// The line is larger than the bound.
    TooLong,
}

/// Reads one line of at most `bound` bytes.
async fn line(reader: &mut (impl AsyncBufRead + Unpin), bound: usize) -> std::io::Result<Line> {
    let mut held = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(if held.is_empty() {
                Line::Ended
            } else {
                Line::Read(held)
            });
        }
        let end = available.iter().position(|byte| *byte == b'\n');
        let taken = end.unwrap_or(available.len());
        if held.len() + taken > bound {
            return Ok(Line::TooLong);
        }
        held.extend_from_slice(&available[..taken]);
        let used = taken + usize::from(end.is_some());
        reader.consume(used);
        if end.is_some() {
            return Ok(Line::Read(held));
        }
    }
}

/// A follow that goes on.
struct Follow {
    task: JoinHandle<()>,
    /// Lets the task start, once the response to its request is in the
    /// queue.
    start: Option<oneshot::Sender<()>>,
    /// The position after the last event the follow put in the queue.
    next: Arc<AtomicU64>,
}

impl Drop for Follow {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Connection {
    service: Arc<Service>,
    access: Access,
    /// The entry whose secret the connection presented.
    entry: OnceLock<usize>,
    outbound: Outbound,
    /// The sessions the connection opened, and those whose keys it
    /// presented (RUN-12).
    sees: Mutex<HashSet<SessionId>>,
}

impl Connection {
    fn lock(&self) -> MutexGuard<'_, HashSet<SessionId>> {
        self.sees
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What the connection may do. One that has presented no secret may do
    /// nothing, and reaches no request but `connect`.
    fn grant(&self) -> Grant {
        match &self.access.admission {
            Admission::Trusted(grant) => grant.clone(),
            Admission::Secret(entries) => self
                .entry
                .get()
                .map(|place| entries[*place].1.clone())
                .unwrap_or_default(),
        }
    }

    /// Whether the connection sees a session: one of its own, or a child,
    /// at any depth, of one (RUN-12).
    fn sees(&self, session: &SessionId) -> bool {
        if self.grant().sees_all {
            return true;
        }
        let own = self.lock().clone();
        let mut looked_at = Some(session.clone());
        while let Some(session) = looked_at {
            if own.contains(&session) {
                return true;
            }
            looked_at = self.service.parent(&session);
        }
        false
    }

    /// Refuses a request that would act on a session the connection does not
    /// see, or on a child. A child acts under what its parent's turn passed
    /// it, and is driven by its parent alone: a caller that could add to it
    /// would act under that too (RUN-12, RUN-26).
    fn drives(&self, session: &SessionId) -> Result<(), ProtocolError> {
        self.visible(session)?;
        self.not_worker(session)?;
        match self.service.parent(session) {
            None => Ok(()),
            Some(_) => Err(child_session()),
        }
    }

    fn not_worker(&self, session: &SessionId) -> Result<(), ProtocolError> {
        if self.service.worker_session(session)? {
            return Err(caller(
                Class::authority(),
                "Only serve --requests can resume this request.",
            ));
        }
        Ok(())
    }

    fn visible(&self, session: &SessionId) -> Result<(), ProtocolError> {
        self.sees(session).then_some(()).ok_or_else(no_session)
    }

    /// Presents the secret and the keys of the sessions the connection asks
    /// to see (RUN-7, RUN-12). The refusal of a wrong secret says nothing
    /// else.
    fn connect(&self, params: &ConnectParams) -> Result<ConnectResult, ProtocolError> {
        if let Admission::Secret(entries) = &self.access.admission {
            let presented = params.secret.as_ref().map_or("", |secret| &secret.0);
            // A later `connect` adds keys, and presents the secret the
            // connection was admitted with.
            let admitted = entry_of(entries, presented)
                .is_some_and(|place| *self.entry.get_or_init(|| place) == place);
            if !admitted {
                return Err(caller(
                    Class::authority(),
                    "The connection did not present a secret of this harness.",
                ));
            }
        }
        let mut sessions = Vec::new();
        for key in &params.keys {
            if crate::worker::reserved(key) {
                continue;
            }
            if let Some(session) = self.service.session_of_key(key)? {
                self.lock().insert(session.clone());
                sessions.push(KeyedSession {
                    key: key.clone(),
                    session,
                });
            }
        }
        Ok(ConnectResult { sessions })
    }

    /// Handles a request that neither starts nor stops a follow.
    async fn handle(&self, id: RequestId, call: Call, payload: Option<Vec<u8>>) {
        let out = &self.outbound;
        let grant = &self.grant();
        let state = |session: &SessionId| {
            self.service
                .state(session)
                .map(|session| SessionResult { session })
        };
        match call {
            Call::Connect(params) => out.respond(id, self.connect(&params)).await,
            Call::Describe(params) => {
                let described = crate::describe::describe(&self.service, grant, params).await;
                out.respond(id, described).await;
            }
            Call::SessionOpen(params) => {
                let opened = if params
                    .idempotency_key
                    .as_ref()
                    .is_some_and(crate::worker::reserved)
                {
                    Err(caller(
                        Class::authority(),
                        "This key is reserved for requests.",
                    ))
                } else {
                    self.service.open_session(grant, params).await
                };
                let opened = opened.and_then(|session| {
                    self.lock().insert(session.clone());
                    state(&session)
                });
                out.respond(id, opened).await;
            }
            Call::SessionList(_) => {
                let sessions = self.service.list(|session| self.sees(session));
                out.respond(id, sessions.map(|sessions| SessionListResult { sessions }))
                    .await;
            }
            Call::SessionGet(params) => {
                // A request may still be waiting for the worker to verify
                // the claim, so `run` may not resume it.
                let found = if grant.sees_all {
                    self.not_worker(&params.session)
                } else {
                    self.visible(&params.session)
                }
                .and_then(|()| match params.resume {
                    Some(cfc) => self
                        .service
                        .check_prompt(&params.session, &cfc.prompt_confidentiality),
                    None => Ok(()),
                });
                let found = match found {
                    // `run --session` follows the run in flight that the
                    // state names, so a task has to carry it (RUN-25).
                    Ok(()) if grant.sees_all => self
                        .service
                        .resume_session(&params.session)
                        .await
                        .map(|session| SessionResult { session }),
                    Ok(()) => state(&params.session),
                    Err(refused) => Err(refused),
                };
                out.respond(id, found).await;
            }
            Call::SessionClose(params) => {
                let closed = match self.drives(&params.session) {
                    Ok(()) => self.service.close(&params.session).await,
                    Err(refused) => Err(refused),
                };
                out.respond(id, closed.map(|session| SessionResult { session }))
                    .await;
            }
            Call::TurnStart(params) => {
                let started = match self.drives(&params.session) {
                    Ok(()) => self.service.start_turn(grant, params).await,
                    Err(refused) => Err(refused),
                };
                out.respond(id, started).await;
            }
            Call::TurnMessage(params) => {
                let added = match self.drives(&params.session) {
                    Ok(()) => self.service.message(grant, params).await,
                    Err(refused) => Err(refused),
                };
                out.respond(id, added).await;
            }
            Call::FilePut(params) => {
                let put = match (self.drives(&params.session), payload) {
                    (Ok(()), Some(bytes)) => self.service.put_file(params, bytes).await,
                    (Err(refused), _) => Err(refused),
                    (Ok(()), None) => {
                        Err(caller(Class::invalid(), "The file's bytes are missing."))
                    }
                };
                out.respond(id, put).await;
            }
            Call::TurnCancel(params) => {
                let canceled = match self.drives(&params.session) {
                    Ok(()) => self.service.cancel(&params.session).await,
                    Err(refused) => Err(refused),
                };
                out.respond(id, canceled).await;
            }
            Call::EventsRead(params) => {
                let read = self.visible(&params.session).and_then(|()| {
                    self.service.read_events(
                        &params.session,
                        params.from,
                        params.limit,
                        params.ceiling.as_ref(),
                    )
                });
                out.respond(id, read).await;
            }
            Call::Export(params) => {
                let exported = self.visible(&params.session).and_then(|()| {
                    self.service
                        .export(grant, &params.session, &params.directory)
                });
                out.respond(id, exported).await;
            }
            // The reader handles these two itself.
            Call::EventsFollow(_) | Call::EventsStop(_) => {}
        }
    }

    /// Starts a follow: each event from `params.from` as it becomes durable,
    /// and the notices of the moment (RUN-8).
    fn follow(&self, id: &RequestId, params: EventsFollowParams) -> Result<Follow, ProtocolError> {
        self.visible(&params.session)?;
        let from = Service::position(params.from)?;
        let notices = self
            .service
            .sends_notices(&params.session, params.ceiling.as_ref())?;
        let (durable, listening) = self.service.followed(&params.session)?;
        let next = Arc::new(AtomicU64::new(from));
        let following = Following {
            service: self.service.clone(),
            outbound: self.outbound.clone(),
            id: id.clone(),
            session: params.session,
            ceiling: params.ceiling,
            next: next.clone(),
            notices,
            #[cfg(feature = "faults")]
            faults: self.access.faults,
        };
        let (start, started) = oneshot::channel();
        Ok(Follow {
            start: Some(start),
            task: tokio::spawn(async move {
                if started.await.is_err() {
                    return;
                }
                // The follow ends when its caller is gone, when it is
                // stopped, or when the store can no longer be read.
                let _ = following.run(durable, listening).await;
            }),
            next,
        })
    }
}

/// What the task of a follow holds.
struct Following {
    service: Arc<Service>,
    outbound: Outbound,
    id: RequestId,
    session: SessionId,
    ceiling: Option<Label>,
    next: Arc<AtomicU64>,
    notices: bool,
    #[cfg(feature = "faults")]
    faults: crate::faults::Faults,
}

impl Following {
    async fn notice(&self, notice: harness_records::Notice) -> Result<(), Gone> {
        if !self.notices {
            return Ok(());
        }
        self.outbound
            .send(&Message::Notice(NoticeFrame {
                follow: self.id.clone(),
                notice,
            }))
            .await
    }

    async fn run(
        self,
        mut durable: tokio::sync::watch::Receiver<u64>,
        mut listening: crate::hub::Listening,
    ) -> Result<(), Gone> {
        #[cfg(feature = "faults")]
        if self.faults.event_lost_on_reconnect && self.next.load(Ordering::Acquire) > 0 {
            self.next.fetch_add(1, Ordering::AcqRel);
        }
        loop {
            let end = *durable.borrow_and_update();
            // What a notice said is in an event that follows it, so the
            // notices that wait are sent before the events.
            while let Ok(notice) = listening.notices.try_recv() {
                self.notice(notice).await?;
            }
            while self.next.load(Ordering::Acquire) < end {
                let next = self.next.load(Ordering::Acquire);
                let page = self
                    .service
                    .page(&self.session, next, PAGE)
                    .map_err(|_| Gone)?;
                if page.is_empty() {
                    return Err(Gone);
                }
                for event in page {
                    let position = event.position;
                    let frame = Message::Event(Box::new(EventFrame {
                        follow: self.id.clone(),
                        event: sent(&event, self.ceiling.as_ref()),
                    }));
                    #[cfg(feature = "faults")]
                    if self.faults.event_sent_twice {
                        self.outbound.send(&frame).await?;
                    }
                    self.outbound
                        .send_then(&frame, || self.next.store(position + 1, Ordering::Release))
                        .await?;
                }
            }
            tokio::select! {
                changed = durable.changed() => changed.map_err(|_| Gone)?,
                Some(notice) = listening.notices.recv() => {
                    // An event that became durable first is sent first only
                    // where no notice waited before it.
                    self.notice(notice).await?;
                }
            }
        }
    }
}

/// Whether a string of `line` may be `file.put`, whatever else it holds and
/// however the string is escaped; a string that does not decode, or that
/// the line cuts off, may be. The bytes that follow such a line are a
/// file's, so a line the harness cannot use ends the connection rather than
/// have them read as requests.
fn names_file_put(line: &[u8]) -> bool {
    let mut rest = line;
    while let Some(start) = rest.iter().position(|&b| b == b'"') {
        let mut end = start + 1;
        while end < rest.len() && rest[end] != b'"' {
            end += if rest[end] == b'\\' { 2 } else { 1 };
        }
        let Some(string) = rest.get(start..=end) else {
            return true;
        };
        if serde_json::from_slice::<String>(string).map_or(true, |s| s == "file.put") {
            return true;
        }
        rest = &rest[end + 1..];
    }
    false
}

/// The session a request acts on, by which requests are ordered.
fn acts_on(call: &Call) -> Option<&SessionId> {
    match call {
        Call::SessionGet(params) | Call::SessionClose(params) | Call::TurnCancel(params) => {
            Some(&params.session)
        }
        Call::TurnStart(params) => Some(&params.session),
        Call::TurnMessage(params) => Some(&params.session),
        Call::EventsRead(params) => Some(&params.session),
        Call::Export(params) => Some(&params.session),
        Call::FilePut(params) => Some(&params.session),
        _ => None,
    }
}

/// Serves the control protocol on a connection until its input ends, its
/// peer is gone, or it breaks the protocol's bounds. The requests that had
/// arrived are completed, and what they started goes on.
pub async fn serve(
    service: Arc<Service>,
    reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    access: Access,
) {
    exchange(service, access, BufReader::new(reader), Lines(&mut writer)).await;
    let _ = writer.shutdown().await;
}

/// Reads exactly one message under the current bound.
pub(crate) trait Input {
    async fn read(&mut self, bound: usize) -> std::io::Result<Line>;

    /// Reads the `bytes` bytes that follow a `file.put` request, or `None`
    /// where what follows is not that many bytes.
    async fn payload(&mut self, bytes: usize) -> std::io::Result<Option<Vec<u8>>>;
}

impl<R: AsyncRead + Unpin> Input for BufReader<R> {
    async fn read(&mut self, bound: usize) -> std::io::Result<Line> {
        line(self, bound).await
    }

    async fn payload(&mut self, bytes: usize) -> std::io::Result<Option<Vec<u8>>> {
        use tokio::io::AsyncReadExt;
        // The buffer grows with the bytes that have arrived, to at most twice
        // them, and to exactly `bytes` at the end.
        let mut payload = Vec::new();
        while payload.len() < bytes {
            let left = bytes - payload.len();
            payload.reserve_exact(left.min(payload.len().max(64 * 1024)));
            let room = payload.capacity() - payload.len();
            if (&mut *self)
                .take(room.min(left) as u64)
                .read_buf(&mut payload)
                .await?
                == 0
            {
                return Ok(None);
            }
        }
        Ok(Some(payload))
    }
}

/// Writes a single JSON object, returning false when the peer has gone.
pub(crate) trait Output {
    async fn send(&mut self, bytes: Vec<u8>) -> bool;
}

struct Lines<W>(W);

impl<W: AsyncWrite + Unpin> Output for Lines<W> {
    async fn send(&mut self, mut bytes: Vec<u8>) -> bool {
        bytes.push(b'\n');
        self.0.write_all(&bytes).await.is_ok() && self.0.flush().await.is_ok()
    }
}

/// Drives both transports with the same admission, ordering, and queue bounds.
/// Each read returns one complete JSON message, including any interior whitespace.
pub(crate) async fn exchange(
    service: Arc<Service>,
    access: Access,
    mut read: impl Input,
    writer: impl Output,
) {
    let (queue, queued) = mpsc::unbounded_channel();
    let room = Arc::new(Semaphore::new(QUEUED_BYTES));
    let writing = write(writer, queued, room.clone());
    let first_is_connect = matches!(access.admission, Admission::Secret(_));
    let connection = Arc::new(Connection {
        service,
        access,
        entry: OnceLock::new(),
        outbound: Outbound { queue, room },
        sees: Mutex::new(HashSet::new()),
    });

    let reading = async move {
        if !first_is_connect || admitted(&connection, &mut read).await {
            requests(&connection, &mut read).await;
        }

        // The last holder of the queue is dropped here, so the writer ends when
        // it has written what is in the queue.
        drop(connection);
    };
    tokio::join!(reading, writing);
}

/// Reads the first request of a connection that has to present the secret.
/// A connection whose first line is anything but a `connect` request is
/// closed with no response, and one that presents another secret is closed
/// after its refusal (RUN-7, RUN-12).
async fn admitted(connection: &Arc<Connection>, read: &mut impl Input) -> bool {
    let Ok(Ok(Line::Read(first))) =
        tokio::time::timeout(FIRST_LINE_WAIT, read.read(FIRST_LINE_BYTES)).await
    else {
        return false;
    };
    let Ok(request) = serde_json::from_slice::<Request>(&first) else {
        return false;
    };
    let Ok(Call::Connect(params)) = request.call() else {
        return false;
    };
    let result = connection.connect(&params);
    let admitted = result.is_ok();
    connection.outbound.respond(request.id, result).await;
    admitted
}

async fn requests(connection: &Arc<Connection>, read: &mut impl Input) {
    let out = &connection.outbound;
    let handled = Arc::new(Semaphore::new(REQUESTS));
    let mut follows: HashMap<RequestId, Follow> = HashMap::new();
    // For each session with a request being handled: completes when the last
    // one that arrived has been.
    let mut last: HashMap<SessionId, oneshot::Receiver<()>> = HashMap::new();
    loop {
        // The writer closes the room when the peer is gone.
        let next = tokio::select! {
            next = read.read(LINE_BYTES) => next,
            () = out.queue.closed() => break,
        };
        let line = match next {
            Ok(Line::Read(line)) => line,
            Ok(Line::Ended) | Err(_) => break,
            Ok(Line::TooLong) => {
                let message = "The line is larger than the bound on a message.";
                out.respond::<()>(RequestId::from(""), Err(caller(Class::invalid(), message)))
                    .await;
                break;
            }
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let request: Request = match serde_json::from_slice(&line) {
            Ok(request) => request,
            Err(error) => {
                // A message that is no request has no identifier to respond
                // to, so the response names none.
                let message = format!("The line is not a request: {}.", unread::said(&error));
                out.respond::<()>(RequestId::from(""), Err(caller(Class::invalid(), message)))
                    .await;
                if names_file_put(&line) {
                    break;
                }
                continue;
            }
        };
        let id = request.id.clone();
        let call = match request.call() {
            Ok(call) => call,
            Err(error) => {
                let class = match error {
                    CallError::UnknownMethod(_) => Class::unsupported(),
                    CallError::Params(_) => Class::invalid(),
                };
                let message = match &error {
                    CallError::UnknownMethod(_) => format!("{error}."),
                    CallError::Params(error) => format!(
                        "The parameters of `{}` cannot be used: {}.",
                        request.method,
                        unread::said(error)
                    ),
                };
                let refused = ProtocolError {
                    field: match &error {
                        CallError::UnknownMethod(_) => None,
                        CallError::Params(error) => unread::field(&error.to_string()),
                    },
                    ..caller(class, message)
                };
                out.respond::<()>(id, Err(refused)).await;
                // What follows a `file.put` the harness cannot read is bytes
                // of unknown length, never requests.
                if request.method == "file.put" {
                    break;
                }
                continue;
            }
        };
        match call {
            Call::EventsFollow(params) => {
                follows.retain(|_, follow| !follow.task.is_finished());
                let started = if follows.contains_key(&id) {
                    Err(caller(
                        Class::invalid(),
                        "A follow of this connection has that identifier.",
                    ))
                } else if follows.len() >= FOLLOWS {
                    Err(caller(
                        LoopClass::Limit.into(),
                        "The connection has as many follows as it may.",
                    ))
                } else {
                    Ok(())
                };
                match started.and_then(|()| connection.follow(&id, params)) {
                    Ok(mut follow) => {
                        let start = follow.start.take();
                        follows.insert(id.clone(), follow);
                        out.respond(id, Ok(EventsFollowResult {})).await;
                        if let Some(start) = start {
                            let _ = start.send(());
                        }
                    }
                    Err(refused) => out.respond::<()>(id, Err(refused)).await,
                }
            }
            Call::EventsStop(EventsStopParams { follow }) => {
                let stopped = match follows.remove(&follow) {
                    Some(mut follow) => {
                        follow.task.abort();
                        // Once the task has ended, it puts nothing in the
                        // queue after the response.
                        let _ = (&mut follow.task).await;
                        Ok(EventsStopResult {
                            next: follow.next.load(Ordering::Acquire),
                        })
                    }
                    None => Err(caller(
                        Class::not_found(),
                        "The connection has no follow of that identifier.",
                    )),
                };
                out.respond(id, stopped).await;
            }
            call => {
                // A file's bytes follow its request, and are read before the
                // next request is.
                let payload = match &call {
                    Call::FilePut(params) => {
                        let Some(bytes) = usize::try_from(params.bytes)
                            .ok()
                            .filter(|bytes| *bytes <= FILE_BYTES)
                        else {
                            let message = "The file is larger than the bound on a file.";
                            out.respond::<()>(id, Err(caller(Class::invalid(), message)))
                                .await;
                            break;
                        };
                        let payload = tokio::select! {
                            payload = read.payload(bytes) => payload,
                            () = out.queue.closed() => break,
                        };
                        match payload {
                            Ok(Some(payload)) => Some(payload),
                            Ok(None) | Err(_) => break,
                        }
                    }
                    _ => None,
                };
                let Ok(slot) = handled.clone().acquire_owned().await else {
                    break;
                };
                last.retain(|_, done| {
                    done.try_recv()
                        .is_err_and(|error| error == oneshot::error::TryRecvError::Empty)
                });
                let (done, completed) = oneshot::channel();
                let before = acts_on(&call)
                    .cloned()
                    .and_then(|session| last.insert(session, completed));
                let connection = connection.clone();
                let service = connection.service.clone();
                service.spawn(async move {
                    if let Some(before) = before {
                        let _ = before.await;
                    }
                    connection.handle(id, call, payload).await;
                    drop(done);
                    drop(slot);
                });
            }
        }
    }
    drop(follows);
    // The requests that arrived are completed before the connection ends.
    let _ = handled.acquire_many(REQUESTS as u32).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outbound() -> (
        Outbound,
        mpsc::UnboundedReceiver<(Vec<u8>, OwnedSemaphorePermit)>,
    ) {
        let (queue, queued) = mpsc::unbounded_channel();
        let room = Arc::new(Semaphore::new(QUEUED_BYTES));
        (Outbound { queue, room }, queued)
    }

    #[tokio::test]
    async fn a_message_above_the_bound_waits_until_nothing_else_does() {
        let (out, mut queued) = outbound();
        out.respond(RequestId::from("small"), Ok("x")).await;
        let large = "x".repeat(QUEUED_BYTES + 1);
        let sent = tokio::spawn({
            let out = out.clone();
            async move { out.respond(RequestId::from("large"), Ok(large)).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        // It is not in the queue beside the other, and neither is its text.
        let (_, held) = queued.recv().await.unwrap();
        assert!(queued.try_recv().is_err());
        assert!(!sent.is_finished());
        drop(held);
        let (line, held) = queued.recv().await.unwrap();
        assert!(line.len() > QUEUED_BYTES);
        sent.await.unwrap();
        // Nothing joins it.
        assert_eq!(out.room.available_permits(), 0);
        drop(held);
        assert_eq!(out.room.available_permits(), QUEUED_BYTES);
    }

    #[tokio::test]
    async fn a_message_is_encoded_when_it_has_its_room() {
        struct Watched(Arc<AtomicU64>);
        impl Serialize for Watched {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.fetch_add(1, Ordering::SeqCst);
                serializer.serialize_str("held")
            }
        }
        let (out, _queued) = outbound();
        let all = out.room(QUEUED_BYTES).await.ok().unwrap();
        let encoded = Arc::new(AtomicU64::new(0));
        let waiting = tokio::spawn({
            let (out, watched) = (out.clone(), Watched(encoded.clone()));
            async move { out.respond(RequestId::from("one"), Ok(watched)).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        // It was counted, and its text is not kept.
        assert_eq!(encoded.load(Ordering::SeqCst), 1);
        drop(all);
        waiting.await.unwrap();
        assert_eq!(encoded.load(Ordering::SeqCst), 2);
    }
}
