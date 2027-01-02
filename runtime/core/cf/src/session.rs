//! A line-oriented transport for hosts that keep several views open.
//!
//! Requests run concurrently on one signed connection, which every follow
//! shares. When there are many follows, further sessions on that connection
//! carry some of them. By default the session ends its work with that
//! connection. With `--recover` it replaces a lost connection, but never on a
//! timer: a new one is opened at once after a loss, and otherwise when the host
//! asks for something. The [CLI manual](../../../../docs/development/cf.md)
//! describes the operations.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    io::{self, BufRead, Write},
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex, mpsc as blocking},
};

use commonfabric_core_client::{
    Address, Client, ClientError, Condition, Delivery, Edit, Entity, Failure, Id, Journal,
    LabeledOutcome, LockEdit, Result, Retirement, Save, SourceBundle, Surface, at, fixed, random,
    usage,
};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Diagnostic, Limits, LockMode, PlanLock, Severity,
    compile_in_process, lock::Edits,
};
use serde_json::{Map, Value, json};
use tokio::{
    sync::{Mutex as AsyncMutex, mpsc, watch},
    task::{JoinHandle, spawn_blocking, spawn_local},
};

use crate::{
    View, address, args::Cli, args::SessionOptions, bundle::rejected, failure, follow_view, keys,
    view,
};

/// Operations that journal the event the host names before sending it.
const WRITES: [&str; 6] = [
    "call",
    "call_reviewed",
    "create",
    "redeem",
    "save",
    "set_root",
];

/// Operations that the session never runs again by itself: a review needs a new
/// decision, a row reference is known only to the connection that received it,
/// and a replayed event may have reached the deployment.
const UNREPEATABLE: [&str; 3] = ["call_reviewed", "read_row", "replay"];

/// How many follows one session of the connection carries. A server allows a
/// session 256 subscriptions unless it is configured otherwise. A read needs a
/// free one for as long as it takes.
const FOLLOWS_PER_SESSION: usize = 48;

fn write_line(line: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()?;
    Ok(())
}

fn send(id: u64, reply: Value) -> Result<()> {
    write_line(json!({"id":id,"reply":reply}))
}

/// A decision that the host has been asked for. The one-use challenge keeps a
/// line written before the question from answering it.
struct Question {
    challenge: String,
    decision: blocking::Sender<bool>,
}

/// The open questions by the request that asks. `None` once standard input has
/// closed, after which every question is declined.
struct Questions(Mutex<Option<HashMap<u64, Question>>>);

impl Questions {
    /// Asks and returns where the decision arrives. A dropped sender declines.
    fn ask(&self, id: u64, kind: &str, terms: &Value) -> Result<blocking::Receiver<bool>> {
        let (decision, answer) = blocking::channel();
        let challenge = hex::encode(random::<16>()?);
        if let Some(open) = self.0.lock().unwrap().as_mut() {
            let question = Question {
                challenge: challenge.clone(),
                decision,
            };
            open.insert(id, question);
        } else {
            return Ok(answer);
        }
        write_line(json!({
            "id":id, "question":{"kind":kind,"challenge":challenge,"terms":terms}
        }))?;
        Ok(answer)
    }

    /// Settles the question of request `id`. Anything but `true` with the
    /// question's own challenge declines it.
    fn answer(&self, id: u64, message: &Value) {
        let asked = self
            .0
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|open| open.remove(&id));
        if let Some(asked) = asked {
            let own = message["challenge"] == asked.challenge;
            let _ = asked.decision.send(own && message["confirmed"] == true);
        }
    }

    fn close(&self) {
        *self.0.lock().unwrap() = None;
    }
}

/// A session that carries follows. Each follow holds a clone of `seat`.
#[derive(Clone)]
struct Lane {
    client: Client,
    seat: Rc<()>,
}

impl Lane {
    fn new(client: Client) -> Self {
        Self {
            client,
            seat: Rc::new(()),
        }
    }

    fn has_room(&self) -> bool {
        // The lane itself holds one.
        Rc::strong_count(&self.seat) <= FOLLOWS_PER_SESSION
    }
}

/// One connection, numbered so that a request can discard only its own.
#[derive(Clone)]
struct Lease {
    number: u64,
    client: Client,
    /// The sessions that carry follows. The first is `client`, which also
    /// carries every request.
    lanes: Rc<RefCell<Vec<Lane>>>,
    /// Held while a session is opened. The connection opens one at a time.
    opening: Rc<AsyncMutex<()>>,
}

impl Lease {
    fn new(number: u64, client: Client) -> Self {
        Self {
            number,
            lanes: Rc::new(RefCell::new(vec![Lane::new(client.clone())])),
            client,
            opening: Default::default(),
        }
    }

    /// Whether the connection and every session on it are open.
    fn is_connected(&self) -> bool {
        self.lanes
            .borrow()
            .iter()
            .all(|lane| lane.client.is_connected())
    }

    /// A session with room for one more follow, opened if there is none.
    async fn lane(&self) -> Result<Lane> {
        let _turn = self.opening.lock().await;
        let free = self
            .lanes
            .borrow()
            .iter()
            .find(|lane| lane.has_room())
            .cloned();
        if let Some(lane) = free {
            return Ok(lane);
        }
        let client = match self.client.open_parallel_session().await {
            Ok(client) => client,
            Err(error) if ClientError::is_lost_connection(error.as_ref()) => return Err(error),
            // This says nothing about the view, so it must not read as a refusal.
            Err(error) => {
                let message = format!("No session has room for another follow: {error}");
                return Err(ClientError::Other(message).into());
            }
        };
        let lane = Lane::new(client);
        self.lanes.borrow_mut().push(lane.clone());
        Ok(lane)
    }
}

/// Keeps an event to one request. Without it, `retire` could prove that an
/// event was never recorded just before another request sends it.
struct InUse<'a>(&'a RefCell<HashSet<Id>>, Id);

impl<'a> InUse<'a> {
    fn claim(events: &'a RefCell<HashSet<Id>>, event: Id) -> Result<Self> {
        if !events.borrow_mut().insert(event) {
            return Err(ClientError::JournalAlreadyUsed(hex::encode(event)).into());
        }
        Ok(Self(events, event))
    }
}

impl Drop for InUse<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().remove(&self.1);
    }
}

struct Session {
    cli: Cli,
    options: SessionOptions,
    journal: Journal,
    lease: AsyncMutex<Option<Lease>>,
    /// The connection that `lease` holds, readable while a task waits for or
    /// holds that lock.
    current: RefCell<Option<Lease>>,
    /// The number of the newest connection.
    newest: watch::Sender<u64>,
    /// Advances whenever a request of the host finds the deployment reachable.
    /// Starting a follow is such a request. A follow that replaces a lost
    /// connection by itself does not advance it, since follows that a server
    /// keeps dropping would then wake each other without end.
    reached: watch::Sender<u64>,
    /// The newest connection when an attempt to replace it last failed.
    unreplaced: Cell<Option<u64>>,
    questions: Arc<Questions>,
    /// Events that a request is sending or giving up.
    in_use: RefCell<HashSet<Id>>,
    /// Holds each reviewed call until the one before it is decided.
    review: AsyncMutex<()>,
}

impl Session {
    /// Opens a connection with the key and delegations now in their files.
    async fn open(&self, slot: &mut Option<Lease>) -> Result<Lease> {
        *slot = None;
        self.current.take();
        let newest = *self.newest.borrow();
        self.unreplaced.set(Some(newest));
        let endpoint = self
            .cli
            .server
            .as_deref()
            .ok_or_else(|| usage("Set --server or CF_SERVER"))?;
        let credentials = keys::credentials(&self.cli)?;
        let mut client =
            Client::connect(endpoint, credentials, self.journal.clone(), self.cli.branch).await?;
        // The client's own reconnect would leave the other users of this lease
        // on the previous connection.
        client.manual_recovery();
        let lease = Lease::new(newest + 1, client);
        *slot = Some(lease.clone());
        self.current.replace(Some(lease.clone()));
        self.newest.send_replace(lease.number);
        Ok(lease)
    }

    /// The connection for a request of the host, opened if there is none.
    async fn lease(&self) -> Result<Lease> {
        let mut slot = self.lease.lock().await;
        if let Some(lease) = &*slot {
            return Ok(lease.clone());
        }
        let lease = self.open(&mut slot).await?;
        self.reached();
        Ok(lease)
    }

    /// The connection that replaces a lost one. `None` when an attempt to
    /// replace it has already failed, so that several follows make one attempt.
    async fn replacement(&self) -> Result<Option<Lease>> {
        let mut slot = self.lease.lock().await;
        match &*slot {
            Some(lease) => Ok(Some(lease.clone())),
            None if self.unreplaced.get() == Some(*self.newest.borrow()) => Ok(None),
            None => self.open(&mut slot).await.map(Some),
        }
    }

    /// Makes the next request open a connection, unless one has replaced
    /// `number` already.
    async fn discard(&self, number: u64) {
        let mut slot = self.lease.lock().await;
        if slot.as_ref().is_some_and(|lease| lease.number == number) {
            *slot = None;
            self.current.take();
        }
    }

    fn reached(&self) {
        self.reached.send_modify(|count| *count += 1);
    }

    async fn request(&self, id: u64, message: &Value) -> Result<Value> {
        let name = text(message, "op")?;
        let claimed = match name {
            "clear" | "replay" | "retire" => Some(fixed(text(message, "event")?)?),
            _ => journaled_event(message),
        };
        let _claim = claimed
            .map(|event| InUse::claim(&self.in_use, event))
            .transpose()?;
        match name {
            "connect" => {
                let keep = flag(message, "keep")?;
                let client = if self.options.recover {
                    let mut slot = self.lease.lock().await;
                    let lease = match &*slot {
                        Some(lease) if keep && lease.is_connected() => lease.clone(),
                        _ => self.open(&mut slot).await?,
                    };
                    self.reached();
                    lease.client
                } else {
                    let client = self.lease().await?.client;
                    if !client.is_connected() {
                        return Err(ClientError::Unreachable("Session ended".into()).into());
                    }
                    client
                };
                return Ok(json!({
                    "status":"connected","principal":client.principal().as_str(),
                    "deployment":client.deployment().as_str()
                }));
            }
            "pending" => {
                return Ok(json!({"status":"journal","entries":self.journal.list(true)?}));
            }
            "clear" => {
                let event = text(message, "event")?;
                self.journal.clear(fixed(event)?)?;
                return Ok(json!({"status":"cleared","event":event}));
            }
            "bundle" => {
                let root = optional(message, "root")?.map(Path::new);
                let bundle = crate::bundle::bundle(Path::new(text(message, "entry")?), root, None)?;
                return Ok(json!({
                    "status":"bundled","entry":bundle.entry,"modules":bundle.modules
                }));
            }
            "next_lock" => return next_lock(message).await,
            _ => {}
        }
        let mut repeated = false;
        loop {
            let lease = self.lease().await?;
            let result = self.run(lease.client, id, name, message).await;
            let lost = match &result {
                Err(error) => ClientError::is_lost_connection(error.as_ref()),
                Ok(_) => false,
            };
            if !lost {
                self.reached();
                return result;
            }
            if !self.options.recover {
                return result;
            }
            self.discard(lease.number).await;
            if repeated || !self.repeatable(name, message) {
                return result;
            }
            repeated = true;
        }
    }

    /// Whether a request cut off by a lost connection can run again without
    /// the host deciding. A write can only if it was never journaled, which
    /// means that it was never sent.
    fn repeatable(&self, name: &str, message: &Value) -> bool {
        !UNREPEATABLE.contains(&name)
            && journaled_event(message)
                .is_none_or(|event| self.journal.holds(event).is_ok_and(|held| !held))
    }

    async fn run(&self, mut client: Client, id: u64, name: &str, message: &Value) -> Result<Value> {
        let target = || address(text(message, "address")?);
        let space = || address(text(message, "space")?);
        let event = || fixed(text(message, "event")?);
        let labeled = flag(message, "labeled")?;
        let outcome = |mut outcome: LabeledOutcome| {
            if labeled {
                outcome.json["result_references"] = json!(outcome.result_references);
            }
            outcome.json
        };
        Ok(match name {
            "resolve" => client.resolve(&target()?).await?,
            "describe" => client.describe(&target()?).await?,
            "read" => {
                let view = requested_view(message)?;
                if labeled {
                    let delivery = client.read_labeled(&target()?, crate::view(&view)?).await?;
                    shape(message, with_labels(delivery)?)?
                } else {
                    shape(message, crate::read_view(&mut client, &view).await?)?
                }
            }
            "read_row" => {
                let delivery = client.read_row(&target()?).await?;
                shape(
                    message,
                    if labeled {
                        with_labels(delivery)?
                    } else {
                        delivery.json
                    },
                )?
            }
            "lineage" => {
                let lineage = fixed(text(message, "lineage")?)?;
                match client.installed_lineage(&space()?, lineage).await? {
                    Some((plan, revision)) => json!({
                        "status":"installed","plan_hash":hex::encode(plan),"revision":revision
                    }),
                    None => json!({"status":"not-installed"}),
                }
            }
            "source" => {
                let plan = fixed(text(message, "plan_hash")?)?;
                client.source(&space()?, plan).await?
            }
            "initial_release" => {
                let lineage = fixed(text(message, "lineage")?)?;
                let mut release = client.initial_release(&space()?, lineage).await?;
                release["status"] = json!("found");
                release
            }
            "preview" => {
                let (invitation, secret) = invitation(message)?;
                let preview = client.preview(&target()?, invitation, secret).await?;
                shape(message, preview)?
            }
            // Only `call_reviewed` can ask the host for a person's decision.
            "call" => outcome(
                client
                    .call_labeled(&target()?, message["args"].clone(), event()?, &mut |_| {
                        Ok(false)
                    })
                    .await?,
            ),
            "call_reviewed" => outcome(self.call_reviewed(client, id, message).await?),
            "create" => {
                let root = optional(message, "root")?.map(fixed).transpose()?;
                client
                    .create(flag(message, "home")?, root, event()?)
                    .await?
            }
            "save" => client.send_save(&space()?, save(message)?).await?,
            "set_root" => {
                let space = space()?;
                let instance = instance(&space, text(message, "instance")?)?;
                client.set_root(&space, instance, event()?).await?
            }
            "redeem" => {
                let (invitation, secret) = invitation(message)?;
                outcome(
                    client
                        .redeem_labeled(&target()?, invitation, secret, event()?)
                        .await?,
                )
            }
            "outcome" => outcome(client.outcome_labeled(event()?).await?),
            "replay" => outcome(client.replay_labeled(event()?).await?),
            "probe" => json!({
                "status":"probed","outcome":client.probe_labeled(event()?).await?.map(outcome)
            }),
            "retire" => match client.retire(event()?).await? {
                Retirement::Kept(kept) => outcome(kept),
                Retirement::Unrecorded(unrecorded) => {
                    let terms = json!({"event":text(message, "event")?});
                    let answer = self.questions.ask(id, "retire", &terms)?;
                    let status = if spawn_blocking(move || answer.recv().unwrap_or(false)).await? {
                        unrecorded.remove()?;
                        "retired"
                    } else {
                        "not-recorded"
                    };
                    json!({"status":status,"event":text(message, "event")?})
                }
            },
            _ => return Err(usage("Unknown session operation").into()),
        })
    }

    /// Submits a reviewed call once the host reports a person's decision about
    /// the exact terms that the client derived from the arguments it signs.
    async fn call_reviewed(
        &self,
        mut client: Client,
        id: u64,
        message: &Value,
    ) -> Result<LabeledOutcome> {
        if !self.options.relay_review {
            return Err(usage("call_reviewed needs a session with --relay-review").into());
        }
        let surface = match text(message, "surface")? {
            "native" => Surface::Native,
            "terminal" => Surface::Terminal,
            _ => return Err(usage("Expected a native or terminal surface").into()),
        };
        let target = address(text(message, "address")?)?;
        let event = fixed(text(message, "event")?)?;
        let args = message["args"].clone();
        let questions = self.questions.clone();
        let _turn = self.review.lock().await;
        // The confirmation blocks its thread. The connection and the follows
        // stay on this one.
        let runtime = tokio::runtime::Handle::current();
        spawn_blocking(move || {
            runtime.block_on(
                client.call_reviewed(&target, args, event, surface, &mut |terms| {
                    Ok(questions.ask(id, "review", terms)?.recv().unwrap_or(false))
                }),
            )
        })
        .await?
    }

    /// Streams a view until the deployment ends it. With recovery, whatever
    /// says nothing about the view interrupts the follow, which then starts
    /// again from a new first window: a lost connection, an overflowed queue,
    /// a `busy` deployment or a window that this client cannot decode.
    ///
    /// The deployment ends a follow with the same answer whether the principal
    /// may no longer read the view, the view is gone, or the pattern of its
    /// instance was updated. So a refusal is asked about once more, at once, if
    /// the follow had delivered a window of another plan than the last one that
    /// was refused. An update then brings a window of its new plan, and the
    /// other two are refused again. Comparing plans bounds the attempts when a
    /// view is refused after each first window although nothing changed.
    /// A refusal for a reason that this client does not know ends the follow
    /// (CONN-28).
    async fn follow(&self, id: u64, message: &Value) -> Result<()> {
        let requested = requested_view(message)?;
        if !self.options.recover {
            let lease = self.lease().await?;
            return stream(&lease, id, message, &requested, &RefCell::default()).await;
        }
        let mut newest = self.newest.subscribe();
        let mut reached = self.reached.subscribe();
        let mut interrupted = false;
        // Whether the loss of a connection may still be made good at once.
        let mut may_reopen = true;
        // The plan of the last window that a refusal followed.
        let mut refused = None;
        // The follow itself is a request, so it may open a connection.
        let mut lease = self.lease().await.map(Some);
        loop {
            reached.borrow_and_update();
            // The plan of the last window that was delivered.
            let window = RefCell::new(None);
            let connected = matches!(lease, Ok(Some(_)));
            let error = match lease {
                Ok(None) => None,
                Err(error) => Some(error),
                Ok(Some(open)) => {
                    let streamed = tokio::select! {
                        streamed = stream(&open, id, message, &requested, &window) => streamed,
                        _ = newest.wait_for(|newest| *newest != open.number) =>
                            Err(ClientError::Unreachable("Connection replaced".into()).into()),
                    };
                    let Err(error) = streamed else {
                        return Ok(());
                    };
                    if !open.is_connected() {
                        self.discard(open.number).await;
                    } else if refuses(error.as_ref()) {
                        let last = window.take();
                        if !may_ask_again(error.as_ref(), last.as_deref(), refused.as_deref()) {
                            return Err(error);
                        }
                        refused = last;
                        may_reopen = true;
                        lease = self.replacement().await;
                        continue;
                    }
                    Some(error)
                }
            };
            let delivered = window.take().is_some();
            if let Some(error) = error
                && (delivered || !interrupted)
            {
                let error = self.failure(error);
                send(id, json!({"status":"interrupted","error":error}))?;
                interrupted = true;
            }
            // Without progress, a follow goes on at once only one time.
            // Otherwise a server that drops each one would keep it busy.
            if delivered {
                may_reopen = true;
            } else if connected && may_reopen {
                may_reopen = false;
            } else {
                reached.changed().await?;
                may_reopen = true;
            }
            lease = self.replacement().await;
        }
    }

    /// The reply for an error. `connected` says that the session still has the
    /// connection, so only this request or view failed.
    fn failure(&self, error: Box<dyn std::error::Error + Send + Sync>) -> Value {
        let lost = ClientError::is_lost_connection(error.as_ref());
        let connected = !lost
            && self
                .current
                .borrow()
                .as_ref()
                .is_some_and(Lease::is_connected);
        let mut reply = failure(error);
        reply["connected"] = json!(connected);
        reply
    }

    /// Reports a request that produced no result. For a write, `journaled`
    /// says whether the deployment may have it.
    fn send_failure(
        &self,
        id: u64,
        message: &Value,
        error: Box<dyn std::error::Error + Send + Sync>,
    ) -> Result<()> {
        let journal = match error.downcast_ref::<ClientError>() {
            Some(ClientError::JournalAlreadyUsed(_)) => Some("used"),
            Some(ClientError::JournalUnknown(_)) => Some("unknown"),
            Some(ClientError::JournalPending(_)) => Some("pending"),
            _ => None,
        };
        let mut reply = self.failure(error);
        if let Some(journal) = journal {
            reply["journal"] = json!(journal);
        }
        if let Some(event) = journaled_event(message) {
            reply["event"] = json!(hex::encode(event));
            reply["journaled"] = json!(self.journal.holds(event).ok());
        }
        write_line(json!({"id":id,"reply":reply,"failed":true}))
    }
}

/// The event that this request would journal. A check is not journaled.
fn journaled_event(message: &Value) -> Option<Id> {
    let op = message["op"].as_str()?;
    if !WRITES.contains(&op) || op == "save" && message["check"] == true {
        return None;
    }
    fixed(message["event"].as_str()?).ok()
}

fn text<'a>(message: &'a Value, name: &str) -> Result<&'a str> {
    message[name]
        .as_str()
        .ok_or_else(|| usage("Expected a string field").into())
}

fn optional<'a>(message: &'a Value, name: &str) -> Result<Option<&'a str>> {
    message.get(name).map(|_| text(message, name)).transpose()
}

fn flag(message: &Value, name: &str) -> Result<bool> {
    match message.get(name) {
        None => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| usage("Expected a boolean field").into()),
    }
}

fn requested_view(message: &Value) -> Result<View> {
    let view = View {
        named: flag(message, "named")?,
        address: text(message, "address")?.to_owned(),
        parameters: optional(message, "parameters")?.map(str::to_owned),
        projection: None,
        count: message
            .get("count")
            .map(|n| serde_json::from_value(n.clone()))
            .transpose()
            .map_err(|_| usage("Expected a row count"))?,
        after: optional(message, "after")?.map(str::to_owned),
    };
    if view.named && flag(message, "labeled")? {
        return Err(usage("Request named or labeled edits, not both").into());
    }
    Ok(view)
}

type Invitation = ([u8; 16], Option<Vec<u8>>);

fn invitation(message: &Value) -> Result<Invitation> {
    let secret = optional(message, "secret")?
        .map(hex::decode)
        .transpose()
        .map_err(|_| usage("Expected hex secret"))?;
    Ok((fixed(text(message, "invitation")?)?, secret))
}

/// An instance of `space`, given by its identifier or its address.
fn instance(space: &Address, given: &str) -> Result<Id> {
    if let Ok(id) = fixed(given) {
        return Ok(id);
    }
    let given = address(given)?;
    let Some(Entity::Row(id)) = given.entity() else {
        return Err(usage("Expected an instance identifier or address").into());
    };
    if at(space, Entity::Row(*id), vec![])? != given {
        return Err(usage("Expected an instance in this space").into());
    }
    Ok(*id)
}

fn modules(message: &Value) -> Result<BTreeMap<String, String>> {
    message["modules"]
        .as_object()
        .ok_or_else(|| usage("Expected module texts by path"))?
        .iter()
        .map(|(path, source)| {
            let source = source
                .as_str()
                .ok_or_else(|| usage("Expected module texts by path"))?;
            Ok((path.clone(), source.to_owned()))
        })
        .collect()
}

/// The names of the installed version that a save renames or gives up. A name
/// that is given up has `null` as its new one, so that a misspelled key does
/// not give up anything.
fn lock_edits(message: &Value) -> Result<Vec<LockEdit>> {
    let Some(edits) = message.get("edits") else {
        return Ok(vec![]);
    };
    let edit = |edit: &Value| {
        let named = |value: &Value| {
            let name = value.as_str().filter(|name| !name.is_empty());
            name.map(str::to_owned)
        };
        Some(LockEdit {
            section: named(edit.get("section")?)?,
            name: named(edit.get("name")?)?,
            rename_to: match edit.get("rename_to")? {
                Value::Null => None,
                name => Some(named(name)?),
            },
        })
    };
    edits
        .as_array()
        .and_then(|edits| edits.iter().map(edit).collect())
        .ok_or_else(|| {
            usage("Expected edits with a section, a name and rename_to, a name or null").into()
        })
}

/// The lock that a source gets when it is saved after `lock` with these edits.
/// It is compiled in this process on a thread of its own, so that follows go on
/// meanwhile. A lock that numbers sites by their order is refused, because only
/// the installed source, which the server has, tells which sites those are.
async fn next_lock(message: &Value) -> Result<Value> {
    let lock = PlanLock::parse(text(message, "lock")?)
        .map_err(|_| usage("Expected the lock of a pattern"))?;
    if lock.numbers_sites() {
        return Err(usage(
            "Expected a lock without requests, children or other sites numbered by their order",
        )
        .into());
    }
    let mut edits = BTreeMap::<String, Edits>::new();
    for edit in lock_edits(message)? {
        let section = edits.entry(edit.section).or_default();
        match edit.rename_to {
            Some(name) => section.renames.push((edit.name, name)),
            None => section.retire.push(edit.name),
        }
    }
    let entry = text(message, "entry")?.to_owned();
    let without_pattern = Diagnostic {
        file: entry.clone(),
        line: 1,
        column: 1,
        rule: "PLAN-4".into(),
        severity: Severity::Error,
        message: "the entry has no pattern".into(),
    };
    let request = CompileRequest {
        entry,
        modules: modules(message)?,
        lock: Some(lock),
        lock_mode: LockMode::Update,
        limits: Limits::default(),
        edits,
    };
    match spawn_blocking(move || compile_in_process(&request)).await? {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => {
            let lock = plan.updated_lock.to_json();
            Ok(json!({
                "status":"compiled","lock":lock.map_err(|_| "Invalid compiler lock")?
            }))
        }
        CompileResponse::Analyzed { .. } => Err(rejected(vec![without_pattern]).into()),
        CompileResponse::Rejected(errors) => Err(rejected(errors).into()),
    }
}

fn save(message: &Value) -> Result<Save> {
    let condition = match message.get("revision") {
        None => Condition::First,
        Some(revision) => Condition::Revision(
            revision
                .as_u64()
                .ok_or_else(|| usage("Expected a revision number"))?,
        ),
    };
    let check = flag(message, "check")?;
    // A check is not journaled, so its event ID is never used again.
    let event_id = match optional(message, "event")? {
        None if check => random()?,
        _ => fixed(text(message, "event")?)?,
    };
    let update_lock = flag(message, "update_lock")?;
    let edits = lock_edits(message)?;
    if !edits.is_empty() && !update_lock {
        return Err(usage("Expected update_lock with edits").into());
    }
    Ok(Save {
        bundle: SourceBundle {
            entry: text(message, "entry")?.to_owned(),
            modules: modules(message)?,
            lock: optional(message, "lock")?.map(|lock| lock.as_bytes().to_vec()),
        },
        condition,
        check,
        update_lock,
        edits,
        event_id,
    })
}

/// Leaves out the hex wire bytes when the host asked for a compact delivery.
/// The decoded rows and edits hold the same data.
fn shape(message: &Value, mut delivery: Value) -> Result<Value> {
    if flag(message, "compact")?
        && let Some(fields) = delivery.as_object_mut()
    {
        for name in ["projection", "identifiers", "labels"] {
            fields.remove(name);
        }
    }
    Ok(delivery)
}

/// Adds each label to the edit it covers, and the labels of whole views as
/// `view_labels`.
fn with_labels(delivery: Delivery) -> Result<Value> {
    let mut value = delivery.json;
    let mut views = Vec::new();
    let mut edits = value["edits"]
        .as_array_mut()
        .ok_or("Missing edits")?
        .iter_mut();
    for ((view, slot), changes) in &delivery.changes {
        for change in changes {
            if let Edit::Existence(label) = change {
                views.push(json!({"view":view.0,"slot":slot,"label":label}));
                continue;
            }
            let edit = edits.next().ok_or("Missing decoded edit")?;
            if let Edit::Update { label, fields, .. } = change {
                if edit["op"] != "update" {
                    return Err("Mismatched decoded edit".into());
                }
                let labels: Map<_, _> = fields
                    .iter()
                    .filter_map(|(id, field)| Some((id.to_string(), json!(field.as_ref()?.labels))))
                    .collect();
                edit["row_label"] = json!(label);
                edit["field_labels"] = Value::Object(labels);
            }
        }
    }
    if edits.next().is_some() {
        return Err("Unexpected decoded edit".into());
    }
    value["view_labels"] = Value::Array(views);
    Ok(value)
}

/// Whether the error is the deployment's answer about the request, or a request
/// that this client does not send. `busy` and `plan-changed` say nothing about
/// the view.
fn refuses(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    error.downcast_ref::<Failure>().is_some_and(|failure| {
        !matches!(
            failure.0["status"].as_str(),
            Some("busy" | "closing" | "plan-changed")
        )
    })
}

/// Whether a refusal of a view can be asked about once more. `last` is the plan
/// of the last window that the follow delivered, and `refused` the plan of the
/// last one that a refusal followed. A refusal that this client does not know
/// ends the follow (CONN-28).
fn may_ask_again(
    error: &(dyn std::error::Error + Send + Sync + 'static),
    last: Option<&str>,
    refused: Option<&str>,
) -> bool {
    ClientError::unknown_number(error).is_none() && last.is_some() && last != refused
}

/// Sends every window of a view, and leaves the plan of the last in `window`.
async fn stream(
    lease: &Lease,
    id: u64,
    message: &Value,
    requested: &View,
    window: &RefCell<Option<String>>,
) -> Result<()> {
    let lane = lease.lane().await?;
    let client = lane.client.clone();
    let emit = |delivery: Value| {
        let plan = delivery["plan_hash"].as_str().unwrap_or_default().into();
        send(id, shape(message, delivery)?)?;
        window.replace(Some(plan));
        Ok(())
    };
    if flag(message, "labeled")? {
        return client
            .follow_labeled(
                &address(&requested.address)?,
                view(requested)?,
                |delivery| emit(with_labels(delivery)?),
            )
            .await;
    }
    follow_view(client, requested, emit).await
}

pub(super) async fn run(cli: Cli, options: SessionOptions, journal: Journal) -> Result<Value> {
    if options.recover && cli.deployment.is_none() {
        return Err(usage("Pin --deployment or CF_DEPLOYMENT to use --recover").into());
    }
    let session = Rc::new(Session {
        cli,
        options,
        journal,
        lease: AsyncMutex::new(None),
        current: RefCell::default(),
        newest: watch::Sender::new(0),
        reached: watch::Sender::new(0),
        unreplaced: Cell::new(None),
        questions: Arc::new(Questions(Mutex::new(Some(HashMap::new())))),
        in_use: Default::default(),
        review: AsyncMutex::new(()),
    });
    if session.options.recover {
        // Refuse files that no connection could use before reporting ready.
        keys::credentials(&session.cli)?;
        send(0, json!({"status":"ready"}))?;
    } else {
        session.lease().await?;
    }
    let (tx, mut rx) = mpsc::channel(16);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut tasks: HashMap<u64, (bool, JoinHandle<()>)> = HashMap::new();
    let mut last = 0;
    let result: Result<()> = async {
        while let Some(line) = rx.recv().await {
            let message: Value = serde_json::from_str(&line?)?;
            let id = message["id"]
                .as_u64()
                .ok_or_else(|| usage("Expected a request id"))?;
            tasks.retain(|_, (_, task)| !task.is_finished());
            if message["op"] == "cancel" {
                if let Some((true, task)) = tasks.get(&id) {
                    task.abort();
                }
                continue;
            }
            if message["op"] == "answer" {
                session.questions.answer(id, &message);
                continue;
            }
            if id <= last {
                return Err(usage("Use increasing positive request IDs").into());
            }
            last = id;
            let live = message["op"] == "follow";
            let session = session.clone();
            let task = spawn_local(async move {
                let result = if live {
                    session.follow(id, &message).await
                } else {
                    match session.request(id, &message).await {
                        Ok(reply) => send(id, reply),
                        Err(error) => Err(error),
                    }
                };
                if let Err(error) = result {
                    let _ = session.send_failure(id, &message, error);
                }
            });
            tasks.insert(id, (live, task));
        }
        Ok(())
    }
    .await;
    // End every subscription before waiting on any outstanding write.
    for (live, task) in tasks.values() {
        if *live {
            task.abort();
        }
    }
    session.questions.close();
    let mut drained = Ok(());
    for (live, task) in tasks.into_values() {
        if !live {
            drained = drained.and(task.await);
        }
    }
    result?;
    drained?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_conn_19_an_unknown_refusal_ends_a_follow() {
        let refused = |reply| -> Box<dyn std::error::Error + Send + Sync> { Failure(reply).into() };
        let known = refused(json!({"status":"refused","class":"unavailable"}));
        let unknown = refused(json!({"status":"refused","class":"unknown","number":200}));
        assert!(refuses(known.as_ref()) && refuses(unknown.as_ref()));
        for (last, before, again) in [
            (None, None, false),
            (Some("a"), None, true),
            (Some("a"), Some("a"), false),
            (Some("b"), Some("a"), true),
        ] {
            assert_eq!(may_ask_again(known.as_ref(), last, before), again);
            assert!(!may_ask_again(unknown.as_ref(), last, before));
        }
    }
}
