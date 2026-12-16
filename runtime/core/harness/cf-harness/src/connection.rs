//! One connection of the control protocol: requests in, and responses,
//! events, and notices out, one JSON object on each line (RUN-6 to RUN-12).
//!
//! What a connection can make the process hold is bounded:
//!
//! - a line is at most [`LINE_BYTES`], and at most [`FIRST_LINE_BYTES`]
//!   until the connection has presented the secret;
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

use crate::service::{Grant, PAGE, Service, caller, no_session, sent};

/// The greatest size of a line: a request whose prompt parts carry images.
pub const LINE_BYTES: usize = 32 * 1024 * 1024;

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
const FIRST_LINE_WAIT: Duration = Duration::from_secs(10);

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

impl Outbound {
    /// Puts a message in the queue once there is room for it, then runs
    /// `sent` before anything else can be put there.
    async fn send_then(&self, message: &Message, sent: impl FnOnce()) -> Result<(), Gone> {
        let mut line = serde_json::to_vec(message).map_err(|_| Gone)?;
        line.push(b'\n');
        let cost = (line.len() + MESSAGE_COST).min(QUEUED_BYTES) as u32;
        let room = self
            .room
            .clone()
            .acquire_many_owned(cost)
            .await
            .map_err(|_| Gone)?;
        self.queue.send((line, room)).map_err(|_| Gone)?;
        sent();
        Ok(())
    }

    async fn send(&self, message: &Message) -> Result<(), Gone> {
        self.send_then(message, || {}).await
    }

    async fn respond<T: Serialize>(&self, id: RequestId, result: Result<T, ProtocolError>) {
        let response = match result {
            Ok(result) => Response::result(id.clone(), &result).unwrap_or_else(|_| {
                Response::error(
                    id,
                    caller(Class::fault(), "The result could not be encoded."),
                )
            }),
            Err(error) => Response::error(id, error),
        };
        // A caller that is gone is told nothing.
        let _ = self.send(&Message::Response(response)).await;
    }
}

async fn write(
    mut writer: impl AsyncWrite + Unpin,
    mut queue: mpsc::UnboundedReceiver<(Vec<u8>, OwnedSemaphorePermit)>,
    room: Arc<Semaphore>,
) {
    while let Some((line, held)) = queue.recv().await {
        if writer.write_all(&line).await.is_err() || writer.flush().await.is_err() {
            break;
        }
        drop(held);
    }
    // Whoever waits for room in the queue of a connection that has ended
    // stops waiting.
    room.close();
    let _ = writer.shutdown().await;
}

/// What became of a wait for the next line.
enum Line {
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
        match self.service.parent(session) {
            None => Ok(()),
            Some(_) => Err(caller(
                Class::authority(),
                "The session is a child, and its parent's run alone acts on it.",
            )),
        }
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
    async fn handle(&self, id: RequestId, call: Call) {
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
                let opened = self.service.open_session(grant, params).await;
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
                let found = self
                    .visible(&params.session)
                    .and_then(|()| state(&params.session));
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

/// The member that a failure to decode names, where it names one: a member
/// that is unknown, missing, or there twice (RUN-14).
fn field_at_fault(error: &str) -> Option<String> {
    ["unknown field `", "missing field `", "duplicate field `"]
        .iter()
        .find_map(|said| {
            let (_, rest) = error.split_once(said)?;
            let (field, _) = rest.split_once('`')?;
            Some(field.to_owned())
        })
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
        _ => None,
    }
}

/// Serves the control protocol on a connection until its input ends, its
/// peer is gone, or it breaks the protocol's bounds. The requests that had
/// arrived are completed, and what they started goes on.
pub async fn serve(
    service: Arc<Service>,
    reader: impl AsyncRead + Unpin,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    access: Access,
) {
    let mut reader = BufReader::new(reader);
    let (queue, queued) = mpsc::unbounded_channel();
    let room = Arc::new(Semaphore::new(QUEUED_BYTES));
    let writing = tokio::spawn(write(writer, queued, room.clone()));
    let first_is_connect = matches!(access.admission, Admission::Secret(_));
    let connection = Arc::new(Connection {
        service,
        access,
        entry: OnceLock::new(),
        outbound: Outbound { queue, room },
        sees: Mutex::new(HashSet::new()),
    });

    if !first_is_connect || admitted(&connection, &mut reader).await {
        requests(&connection, &mut reader).await;
    }

    // The last holder of the queue is dropped here, so the writer ends when
    // it has written what is in the queue.
    drop(connection);
    let _ = writing.await;
}

/// Reads the first request of a connection that has to present the secret.
/// A connection whose first line is anything but a `connect` request is
/// closed with no response, and one that presents another secret is closed
/// after its refusal (RUN-7, RUN-12).
async fn admitted(connection: &Arc<Connection>, reader: &mut (impl AsyncBufRead + Unpin)) -> bool {
    let Ok(Ok(Line::Read(first))) =
        tokio::time::timeout(FIRST_LINE_WAIT, line(reader, FIRST_LINE_BYTES)).await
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

async fn requests(connection: &Arc<Connection>, reader: &mut (impl AsyncBufRead + Unpin)) {
    let out = &connection.outbound;
    let handled = Arc::new(Semaphore::new(REQUESTS));
    let mut follows: HashMap<RequestId, Follow> = HashMap::new();
    // For each session with a request being handled: completes when the last
    // one that arrived has been.
    let mut last: HashMap<SessionId, oneshot::Receiver<()>> = HashMap::new();
    loop {
        // The writer closes the room when the peer is gone.
        let read = tokio::select! {
            read = line(reader, LINE_BYTES) => read,
            () = out.queue.closed() => break,
        };
        let line = match read {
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
                let message = format!("The line is not a request: {error}.");
                out.respond::<()>(RequestId::from(""), Err(caller(Class::invalid(), message)))
                    .await;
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
                    CallError::Params(_) => format!("For `{}`, {error}.", request.method),
                };
                let refused = ProtocolError {
                    field: match &error {
                        CallError::UnknownMethod(_) => None,
                        CallError::Params(error) => field_at_fault(&error.to_string()),
                    },
                    ..caller(class, message)
                };
                out.respond::<()>(id, Err(refused)).await;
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
                    connection.handle(id, call).await;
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
