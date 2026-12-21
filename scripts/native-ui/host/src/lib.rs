//! A session shares a signed lease. Each surface owns its current frame and controls.
mod data;
pub use data::Feed;
mod ffi;
mod frame;
mod frames;
mod guest;
#[cfg(test)]
mod refusals;
mod web;
mod widget;
pub use frames::Frames;
pub use web::WebView;

use commonfabric_core_client::{
    Address, Client, ClientError, Credentials, FollowHandle, Journal, Read, Replica, Result,
    parse_lenient, random,
};
use commonfabric_core_identity::SigningKey;
use frame::{Action, Frame, fill};
use serde_json::{Value as J, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};
use tokio::sync::{mpsc as channel, oneshot};
use zeroize::Zeroizing;

pub struct Stream {
    pub frames: Frames,
    events: channel::Sender<J>,
    stop: oneshot::Sender<()>,
    session: Session,
}

#[derive(Clone)]
pub struct Session {
    base: PathBuf,
    open: channel::Sender<Surface>,
    data: channel::Sender<data::Request>,
    web: channel::Sender<web::Page>,
    replica: Option<Retention>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    SignedOut,
    ObserverFailed,
}

impl End {
    fn error(self) -> io::Error {
        io::Error::other(match self {
            Self::SignedOut => "Session signed out",
            Self::ObserverFailed => "Cannot check the local login",
        })
    }
}

type EndSignal = tokio::sync::watch::Receiver<Option<End>>;

#[derive(Clone)]
struct Retention {
    store: Replica,
    end: tokio::sync::watch::Sender<Option<End>>,
}

impl Retention {
    fn ended(&self) -> bool {
        self.end.borrow().is_some()
    }

    // A failed observer stops disclosure. It cannot establish removal or
    // authorize clearing a login. Report the failure once without a path.
    fn finish(&self, reason: End) {
        if self.end.send_if_modified(|slot| {
            if slot.is_some() {
                return false;
            }
            *slot = Some(reason);
            true
        }) && reason == End::ObserverFailed
        {
            eprintln!("{}", reason.error());
        }
    }

    fn observe(&self, result: Result<bool>) {
        match result {
            Ok(true) => (),
            Ok(false) => self.finish(End::SignedOut),
            Err(_) => self.finish(End::ObserverFailed),
        }
    }

    fn check_login(&self) -> bool {
        if !self.ended() {
            self.observe(self.store.login_present());
        }
        !self.ended()
    }

    // REPLICA-56. Observe the login across connection attempts, even if
    // the deployment has withdrawn the offer to store output.
    async fn wait_for_end(&self) {
        let mut signal = self.end.subscribe();
        let observe = async {
            loop {
                let reader = self.clone();
                match tokio::task::spawn_blocking(move || reader.check_login()).await {
                    Ok(true) => (),
                    Ok(false) => return,
                    Err(_) => {
                        self.finish(End::ObserverFailed);
                        return;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        };
        tokio::select! {
            _ = signal.wait_for(Option::is_some) => (),
            _ = observe => (),
        }
    }
}

struct Surface {
    pin: J,
    events: channel::Receiver<J>,
    frames: frames::Publisher,
    focus: u64,
    exit: oneshot::Receiver<()>,
}

impl Session {
    fn ensure_open(&self) -> io::Result<()> {
        if let Some(reason) = self.replica.as_ref().and_then(|r| *r.end.borrow()) {
            return Err(reason.error());
        }
        Ok(())
    }

    fn end_signal(&self) -> Option<EndSignal> {
        self.replica.as_ref().map(|r| r.end.subscribe())
    }

    pub fn open(base: &Path) -> io::Result<Self> {
        Self::start(base, None)
    }

    /// Retain eligible output only when both the local application and
    /// the signed deployment allow it for this reader.
    pub fn with_replica(base: &Path, key: [u8; 32]) -> io::Result<Self> {
        Self::start(base, Some(Zeroizing::new(key)))
    }

    /// Local diagnostics for the app. This never supplies offers to the
    /// connection or sends deployment metadata into a web view.
    pub fn stored_server(
        &self,
        endpoint: &str,
    ) -> io::Result<Option<commonfabric_core_client::StoredDescription>> {
        let Some(replica) = &self.replica else {
            return Ok(None);
        };
        replica
            .store
            .server_description(endpoint)
            .map_err(io::Error::other)
    }

    /// Wait for pending replica writes at an application shutdown boundary.
    pub fn flush_replica(&self) -> io::Result<()> {
        if let Some(replica) = &self.replica {
            replica.store.flush().map_err(io::Error::other)?;
        }
        Ok(())
    }

    pub fn forget_replica(&self) -> io::Result<()> {
        if let Some(replica) = &self.replica {
            replica.finish(End::SignedOut);
            replica.store.erase().map_err(io::Error::other)?;
        }
        Ok(())
    }

    // A cleanup retry must never acquire a lease or replay queued calls.
    pub fn erase_local(base: &Path, key: [u8; 32]) -> io::Result<()> {
        let key = Zeroizing::new(key);
        let env: J = serde_json::from_slice(&fs::read(base.join("session.json"))?)?;
        let creds = credentials(base, &env, None).map_err(io::Error::other)?;
        Self::local_store(base, &creds, &key)?
            .erase()
            .map_err(io::Error::other)
    }

    fn local_store(base: &Path, creds: &Credentials, key: &[u8; 32]) -> io::Result<Replica> {
        Replica::open(&base.join("replica"), creds, None, *key, 32 << 20).map_err(io::Error::other)
    }

    fn start(base: &Path, key: Option<Zeroizing<[u8; 32]>>) -> io::Result<Self> {
        let env: J = serde_json::from_slice(&fs::read(base.join("session.json"))?)?;
        let credentials = Arc::new(credentials(base, &env, None).map_err(io::Error::other)?);
        let replica = key
            .map(|secret| Self::local_store(base, &credentials, &secret))
            .transpose()?
            .map(|store| Retention {
                store,
                end: tokio::sync::watch::Sender::new(None),
            });
        let (open, requests) = channel::channel(16);
        let (web, pages) = channel::channel(16);
        let (data, reads) = channel::channel(16);
        let root = base.to_owned();
        let storage = replica.clone();
        thread::Builder::new()
            .name("fabric-ui".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                if let Err(error) =
                    run_session(root, env, credentials, storage, requests, reads, pages)
                {
                    if std::env::var_os("LAB_TRACE").is_some() {
                        eprintln!("Native session ended: {error}");
                        return;
                    }
                    eprintln!("Native session ended")
                }
            })?;
        Ok(Self {
            base: base.to_owned(),
            open,
            web,
            data,
            replica,
        })
    }

    pub fn surface(&self, app: &str, target: &str) -> io::Result<Stream> {
        self.surface_at(app, target, 0)
    }

    pub fn surface_at(&self, app: &str, target: &str, focus: u64) -> io::Result<Stream> {
        self.ensure_open()?;
        if focus > 9007199254740991 || (target == "widget" && focus != 0) {
            return Err(io::Error::other("Invalid starting item"));
        }
        if app.is_empty() || !app.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(io::Error::other("Invalid app"));
        }
        let slot = match target {
            "web" => "webPanel",
            "android" => "[UI.android]",
            "widget" => "[UI.widget]",
            "terminal" => "[UI.terminal]",
            "swiftUI" => "[UI.swiftUI]",
            _ => return Err(io::Error::other("Invalid platform")),
        };
        let pin: J =
            serde_json::from_slice(&fs::read(self.base.join(format!("{app}-{target}.json")))?)?;
        if pin["slot"] != slot {
            return Err(io::Error::other("Unexpected slot"));
        }
        let (tx, mut frames) = frames::channel();
        frames.end = self.end_signal();
        let (events, rx) = channel::channel(8);
        let (stop, exit) = oneshot::channel();
        self.open
            .try_send(Surface {
                pin,
                events: rx,
                frames: tx,
                focus,
                exit,
            })
            .map_err(|_| io::Error::other("Session unavailable"))?;
        Ok(Stream {
            frames,
            events,
            stop,
            session: self.clone(),
        })
    }
}

impl Stream {
    pub fn next(&self) -> io::Result<J> {
        self.frames
            .recv()
            .map_err(|_| io::Error::other("Subscription closed"))
    }
    pub fn send(&self, n: &J, text: &str) -> io::Result<()> {
        if n.get("reviewSurface").is_some() {
            return Err(io::Error::other("A reviewed control requires confirmation"));
        }
        self.dispatch(json!({"action":n["action"],"value":n["value"],"text":text}))
    }

    /// Attests to a person's activation of a custom control. The host names
    /// its implementation. Only the current mounted record supplies evidence.
    pub fn confirm(&self, control: &J, implemented_ui: &str) -> io::Result<()> {
        if implemented_ui.is_empty() || control["reviewSurface"] != implemented_ui {
            return Err(io::Error::other("Mismatched reviewed UI"));
        }
        self.dispatch(json!({"action":control["action"], "value":control["value"],
                             "text":"", "implementedUI":implemented_ui}))
    }

    fn dispatch(&self, event: J) -> io::Result<()> {
        self.session.ensure_open()?;
        self.events
            .try_send(event)
            .map_err(|_| io::Error::other("Control unavailable"))
    }
}

// Publish only authenticated leases. A reconnect always creates a fresh
// engine so labels, subscription IDs and approvals cannot cross sessions.
#[derive(Clone)]
struct Live {
    client: Client,
    engine: web::Engine,
    queue: channel::Sender<()>,
}

type Lease = tokio::sync::watch::Receiver<Option<Live>>;

// SQLite can be busy in another process. Never make a live screen wait
// for its optional stored copy, even if the connection opens mid-read.
async fn while_offline<T, S>(
    session: &mut tokio::sync::watch::Receiver<Option<S>>,
    read: impl std::future::Future<Output = Result<Option<T>>>,
) -> Result<Option<T>> {
    tokio::select! {
        biased;
        Ok(_) = session.wait_for(Option::is_some) => Ok(None),
        result = read => result,
    }
}

async fn ready(lease: &mut Lease) -> Result<Live> {
    Ok(lease
        .wait_for(Option::is_some)
        .await?
        .as_ref()
        .unwrap()
        .clone())
}

// Wait for a new lease, or retry an idle read that timed out on a live one.
async fn wait_for_rebind(source: &mut Lease) -> Result<()> {
    let connected = source.borrow().is_some();
    if connected
        && let Ok(result) =
            tokio::time::timeout(std::time::Duration::from_secs(1), source.changed()).await
    {
        result?;
    }
    Ok(())
}

// A socket can close between the welcome and the engine inbox opening.
// Use the same reconnect path throughout setup, before publishing a lease.
async fn open_lease(
    server: &str,
    creds: Arc<Credentials>,
    journal: Journal,
    storage: Option<&Retention>,
) -> Result<(Client, commonfabric_core_client::EngineStream, bool)> {
    let mut client = Client::connect_engine(server, creds, journal, None).await?;
    client.manual_recovery();
    // Check the reader and lifetime before publishing this lease.
    // A contended database must not block expiry on other mounts.
    let (stream, attached) = if let Some(retention) = storage {
        open_reader(
            retention,
            |replica| {
                client.attach_replica_with_timeout(replica, std::time::Duration::from_millis(100))
            },
            || Ok(client.engine_deliveries()?),
        )
        .await?
    } else {
        (client.engine_deliveries()?, false)
    };
    Ok((client, stream, attached))
}

async fn open_reader<T, F: std::future::Future<Output = Result<bool>>>(
    retention: &Retention,
    attach: impl FnOnce(Replica) -> F,
    stream: impl FnOnce() -> Result<T>,
) -> Result<(T, bool)> {
    let store = &retention.store;
    if store.locally_retired() {
        return Ok((stream()?, false));
    }
    // Closing for lost authority or features revokes the replica. Only
    // check a live attachment. A deployment can decline storage while
    // continuing to serve the online application.
    let classify = |error| -> Box<dyn std::error::Error + Send + Sync> {
        if store.locally_retired() && !retention.ended() {
            "Replica revoked during connection".into()
        } else {
            error
        }
    };
    let attached = attach(store.clone()).await.map_err(classify)?;
    let inbox = if attached {
        stream().map_err(classify)?
    } else {
        stream()?
    };
    Ok((inbox, attached))
}

async fn maintain(
    base: &Path,
    env: &J,
    creds: Arc<Credentials>,
    storage: Option<Retention>,
    connected: tokio::sync::watch::Sender<Option<Live>>,
) -> Result<()> {
    let server = env["CF_SERVER"].as_str().ok_or("Missing server")?;
    let journal = base.join(env["CF_JOURNAL"].as_str().ok_or("Missing journal")?);
    let mut delay = 1;
    loop {
        match open_lease(
            server,
            creds.clone(),
            Journal(journal.clone()),
            storage.as_ref(),
        )
        .await
        {
            Ok((client, stream, attached)) => {
                let (queue, wake) = channel::channel(1);
                if attached {
                    tokio::task::spawn_local(data::resume(client.clone(), wake));
                }
                let engine = web::Engine::default();
                connected.send_replace(Some(Live {
                    client,
                    queue,
                    engine: engine.clone(),
                }));
                delay = 1;
                let result = engine.deliveries(stream).await;
                connected.send_replace(None);
                if attached
                    && storage
                        .as_ref()
                        .is_some_and(|r| r.store.is_invalid() && !r.ended())
                {
                    return result;
                }
                if let Err(e) = result
                    && !matches!(
                        e.downcast_ref::<ClientError>(),
                        Some(ClientError::Unreachable(_) | ClientError::Timeout)
                    )
                {
                    return Err(e);
                }
            }
            Err(error) => match ClientError::classify(error) {
                ClientError::Unreachable(_) | ClientError::Timeout => (),
                error => {
                    if let Some(replica) = &storage {
                        let store = replica.store.clone();
                        tokio::task::spawn_blocking(move || store.withdraw()).await??;
                    }
                    return Err(error.into());
                }
            },
        }
        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        delay = (delay * 2).min(15);
    }
}

fn run_session(
    base: PathBuf,
    env: J,
    creds: Arc<Credentials>,
    retention: Option<Retention>,
    mut requests: channel::Receiver<Surface>,
    mut reads: channel::Receiver<data::Request>,
    mut pages: channel::Receiver<web::Page>,
) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    tokio::task::LocalSet::new().block_on(&rt, async {
        let (connected, lease) = tokio::sync::watch::channel(None);
        let replica = retention.as_ref().map(|r| r.store.clone());
        let removal = retention.clone();
        let ending = async {
            match removal {
                Some(reader) => reader.wait_for_end().await,
                None => std::future::pending::<()>().await,
            }
        };
        let connection = maintain(&base, &env, creds, retention, connected);
        tokio::pin!(connection, ending);
        loop {
            let surface = tokio::select! {
                _=&mut ending=>return Ok(()),
                result=&mut connection=>return result,
                page=pages.recv()=>{
                    let Some(page)=page else{break};
                    tokio::task::spawn_local(page.run(lease.clone()));
                    continue;
                }
                read=reads.recv()=>{
                    let Some(read)=read else{break};
                    tokio::task::spawn_local(read.run(lease.clone(),replica.clone()));
                    continue;
                }
                surface=requests.recv()=>match surface{Some(surface)=>surface,None=>break},
            };
            let session = lease.clone();
            let cache = replica.clone();
            tokio::task::spawn_local(async move {
                let mut mount = Mount::new(surface.pin, surface.events, surface.focus);
                let run = mount.subscribe(session, cache, &surface.frames);
                tokio::select! {
                    _=surface.exit=>(),
                    outcome=run=>if outcome.is_err(){eprintln!("Native subscription ended")},
                }
            });
        }
        if let Some(storage) = replica.filter(|r| !r.is_invalid()) {
            storage.flush()?;
        }
        Ok(())
    })
}

fn credentials(
    base: &Path,
    env: &J,
    scope: Option<commonfabric_core_identity::Scope>,
) -> Result<Credentials> {
    let setting = |key: &str| env[key].as_str().ok_or("Missing session configuration");
    let server = setting("CF_SERVER")?;
    server
        .strip_prefix("ws://127.0.0.1:")
        .ok_or("Expected loopback")?
        .parse::<u16>()?;
    let bytes = Zeroizing::new(fs::read(base.join(setting("CF_KEY_FILE")?))?);
    let creds = Credentials {
        signer: SigningKey::from_seed(bytes.as_slice().try_into()?),
        chain: vec![],
        scope,
        deployment: Some(setting("CF_DEPLOYMENT")?.parse()?),
    };
    Ok(creds)
}

#[cfg(test)]
async fn connect(
    base: &Path,
    env: &J,
    scope: Option<commonfabric_core_identity::Scope>,
) -> Result<Client> {
    let creds = credentials(base, env, scope)?;
    let setting = |key: &str| env[key].as_str().ok_or("Missing session configuration");
    let server = setting("CF_SERVER")?;
    let mut client = Client::connect(
        server,
        Arc::new(creds),
        Journal(base.join(setting("CF_JOURNAL")?)),
        None,
    )
    .await?;
    client.manual_recovery();
    Ok(client)
}

// A local replica can supply stored frames before its first live delivery.
#[derive(Clone, Copy, PartialEq)]
enum Status {
    Current,
    Stored,
}

trait Backend {
    type Feed;
    async fn follow(&mut self, address: &Address, cursor: u64, pin: &J) -> Result<Self::Feed>;
    async fn next(&mut self, feed: &mut Self::Feed) -> Result<(J, Status)>;
    async fn unfollow(&mut self, feed: Self::Feed) -> Result<()>;
    async fn call(&mut self, address: &Address, args: J) -> Result<J>;
    async fn mounted_gesture(&mut self, address: &Address, review: &J, pin: &J) -> Result<J>;
}

#[derive(Clone)]
struct Remote(Client);
struct Subscription {
    handle: FollowHandle,
    widget: Option<widget::Export>,
    window: Option<commonfabric_core_client::OutputWindow>,
}

fn surface_query(pin: &J, cursor: u64) -> Option<(J, Read)> {
    let mut parameters = vec![1, 0, 0, 0, 3];
    parameters.extend_from_slice(&(cursor as f64).to_le_bytes());
    (pin["slot"] != "[UI.widget]").then_some((
        J::Null,
        Read {
            parameters,
            count: Some(1),
            ..Read::default()
        },
    ))
}

impl Backend for Remote {
    type Feed = Subscription;
    async fn follow(&mut self, address: &Address, cursor: u64, pin: &J) -> Result<Subscription> {
        if let Some((_, options)) = surface_query(pin, cursor) {
            return Ok(Subscription {
                handle: self.0.follow_output(address, options).await?,
                window: Some(Default::default()),
                widget: None,
            });
        }
        let widget = pin["slot"] == "[UI.widget]";
        let mut parameters = vec![1, 0, 0, 0, 3];
        parameters.extend_from_slice(&(cursor as f64).to_le_bytes());
        let handle = self
            .0
            .follow_handle(
                address,
                Read {
                    count: Some(1),
                    parameters,
                    ..Read::default()
                },
            )
            .await?;
        Ok(Subscription {
            handle,
            widget: widget.then(|| widget::Export::new(address)).transpose()?,
            window: None,
        })
    }
    async fn next(&mut self, feed: &mut Subscription) -> Result<(J, Status)> {
        if let Some(window) = &mut feed.window {
            let (_, receipt) = window.next_labeled(&mut feed.handle).await?;
            return Ok((receipt, Status::Current));
        }
        let packet = feed.handle.labeled().await?;
        if let Some(export) = &mut feed.widget {
            export.check(&self.0, &packet).await?;
        }
        Ok((packet.json, Status::Current))
    }
    async fn unfollow(&mut self, feed: Subscription) -> Result<()> {
        Ok(feed.handle.unfollow().await?)
    }
    async fn call(&mut self, address: &Address, args: J) -> Result<J> {
        self.0
            .call(address, args, random()?, &mut |_| Ok(false))
            .await
    }
    async fn mounted_gesture(&mut self, address: &Address, review: &J, pin: &J) -> Result<J> {
        self.0
            .mounted_gesture(address, random()?, review, pin)
            .await
    }
}

enum Decision {
    Committed,
    Busy,
    Refused,
    StaleRender,
}

fn decision(reply: Result<J>) -> Result<Decision> {
    match reply.map_err(ClientError::classify) {
        Ok(reply) => match reply["status"].as_str() {
            Some("committed" | "withheld") => Ok(Decision::Committed),
            Some("rejected" | "refused") => Ok(Decision::Refused),
            Some("busy") => Ok(Decision::Busy),
            _ => Err("Unknown action outcome".into()),
        },
        Err(ClientError::Protocol(reason)) if reason == "StaleRender" => Ok(Decision::StaleRender),
        Err(error) if error.is_busy() => Ok(Decision::Busy),
        Err(error) if error.is_refused() => Ok(Decision::Refused),
        Err(error) => Err(error.into()),
    }
}

struct Mount {
    pin: J,
    events: channel::Receiver<J>,
    cursor: u64,
    generation: u64,
}

impl Mount {
    fn new(pin: J, events: channel::Receiver<J>, cursor: u64) -> Self {
        Self {
            pin,
            events,
            cursor,
            generation: 0,
        }
    }

    fn disconnected(&self) -> Result<J> {
        let kind = match self.pin["slot"].as_str() {
            Some("[UI.terminal]") => "tui-text",
            Some("[UI.swiftUI]") => "swift-text",
            Some("[UI.android]") => "android-text",
            Some("webPanel") => "web-text",
            _ => return Err("View unavailable".into()),
        };
        Ok(json!({"status":"reconnecting", "cursor":self.generation,
            "root":{"kind":kind,"action":"","key":"","text":"Reconnecting…",
                    "style":"","value":0,"size":1,"children":[]}}))
    }

    async fn stored(
        &self,
        replica: &Replica,
    ) -> Result<Option<commonfabric_core_client::StoredOutput>> {
        let Some((args, options)) = surface_query(&self.pin, self.cursor) else {
            return Ok(None);
        };
        let address = parse_lenient(self.pin["follow"].as_str().ok_or("Missing view")?, None)?;
        let store = replica.clone();
        tokio::task::spawn_blocking(move || store.load(&address, &args, &options)).await?
    }

    async fn subscribe(
        &mut self,
        mut session: Lease,
        replica: Option<Replica>,
        frames: &frames::Publisher,
    ) -> Result<()> {
        loop {
            let result = self.bind(&mut session, replica.as_ref(), frames).await;
            let Err(error) = result else { return Ok(()) };
            let error = ClientError::classify(error);
            if self.pin["slot"] == "[UI.widget]"
                || !matches!(error, ClientError::Unreachable(_) | ClientError::Timeout)
            {
                return Err(error.into());
            }
            // A new lease gets a fresh control namespace, even at the same cursor.
            frames.publish(self.disconnected()?)?;
            while self.events.try_recv().is_ok() {}
            wait_for_rebind(&mut session).await?;
        }
    }

    async fn bind(
        &mut self,
        session: &mut Lease,
        replica: Option<&Replica>,
        frames: &frames::Publisher,
    ) -> Result<()> {
        let mut retained = None;
        if let Some(store) = replica
            && let Some(cache) = while_offline(session, self.stored(store)).await?
            && let Some((root, _)) = decode(&cache.snapshot, &self.pin, &[0; 32], Status::Stored)?
        {
            let clear = self.disconnected()?;
            let value = json!({"root":root,"cursor":self.generation,"status":"stored"});
            frames.stored(value, store.clone(), cache.lease(), clear.clone())?;
            retained = Some((store, cache.lease(), clear));
        }
        let (signal, first) = oneshot::channel();
        let run = async {
            let live = ready(session).await?;
            self.drive(Remote(live.client), frames, Some(signal)).await
        };
        tokio::pin!(run);
        if let Some((store, held, clear)) = retained {
            tokio::select! {
                biased;
                result = &mut run => return result,
                _ = first => (),
                _ = data::expired(store,&held) => frames.publish(clear)?,
            }
        }
        run.await
    }

    async fn drive(
        &mut self,
        mut client: impl Backend,
        frames: &frames::Publisher,
        mut first: Option<oneshot::Sender<()>>,
    ) -> Result<()> {
        let pin = &self.pin;
        let address = parse_lenient(pin["follow"].as_str().ok_or("Missing view")?, None)?;

        let trace = |op: &str, id: u64| {
            if std::env::var_os("LAB_TRACE").is_some() {
                eprintln!("{op} {id}")
            }
        };

        let mut stale = false;
        loop {
            self.generation += 1;
            let generation = self.generation;
            let salt = random::<32>()?;
            trace("follow", generation);
            let mut stream = client.follow(&address, self.cursor, pin).await?;
            let mut snapshot = J::Null;
            let mut frame = Frame::default();
            loop {
                let event = tokio::select! {
                    biased;
                    packet = client.next(&mut stream) => {
                        let (receipt,status) = packet?;
                        trace(receipt["status"].as_str().ok_or("Missing status")?, generation);
                        if let Some((root,next)) = decode(&receipt,pin,&salt,status)? {
                            frame = next;
                            snapshot = json!({"root":root, "cursor":generation,
                                "status": if status==Status::Stored {"stored"} else {"current"}});
                            let mut display = snapshot.clone();
                            if stale {
                                display["actionError"] = json!("Review expired. Check the new details before trying again.");
                                stale = false;
                            }
                            frames.publish(display)?;
                            if let Some(signal) = first.take() {
                                let _ = signal.send(());
                            }
                        }
                        continue;
                    }
                    event = self.events.recv() => event,
                };
                let Some(event) = event else { return Ok(()) };
                let Some(token) = event["action"].as_str() else {
                    continue;
                };
                let Some((value, action)) = frame.controls.get(token) else {
                    continue;
                };
                if event["value"] != *value {
                    continue;
                }
                match action {
                    Action::Gesture(_, review) => {
                        if event["implementedUI"] != review["shown"]["surface"] {
                            let mut notice = snapshot.clone();
                            notice["actionError"] = json!("Mismatched reviewed UI");
                            frames.publish(notice)?;
                            continue;
                        }
                    }
                    _ if !event["implementedUI"].is_null() => continue,
                    _ => {}
                }
                let reply = match action {
                    Action::Select => {
                        self.cursor = *value;
                        trace("cancel", generation);
                        client.unfollow(stream).await?;
                        break;
                    }
                    Action::Call(addr, args) => {
                        let mut args = args.clone();
                        if fill(&mut args, &event, &pin["viewer"]).is_err() {
                            let mut notice = snapshot.clone();
                            notice["actionError"] = json!("Invalid action input");
                            frames.publish(notice)?;
                            continue;
                        }
                        trace("call", generation);
                        client.call(&parse_lenient(addr, None)?, args).await
                    }
                    Action::Gesture(addr, review) => {
                        trace("gesture", generation);
                        client
                            .mounted_gesture(&parse_lenient(addr, None)?, review, pin)
                            .await
                    }
                };
                match decision(reply)? {
                    Decision::Committed => (),
                    Decision::Busy => {
                        let mut notice = snapshot.clone();
                        notice["actionError"] =
                            json!("Service busy. Check the action and try again.");
                        frames.publish(notice)?;
                        continue;
                    }
                    Decision::Refused => {
                        let mut notice = snapshot.clone();
                        notice["actionError"] = json!("Action refused");
                        frames.publish(notice)?;
                        continue;
                    }
                    Decision::StaleRender => {
                        // Refresh the view only. A new control and receipt require
                        // another activation by the person reviewing the action.
                        stale = true;
                        client.unfollow(stream).await?;
                        break;
                    }
                }
                frame.controls.remove(token);
                trace("committed", generation);
            }
        }
    }
}

#[cfg(test)]
async fn drive(
    client: impl Backend,
    pin: J,
    events: channel::Receiver<J>,
    frames: frames::Publisher,
    cursor: u64,
) -> Result<()> {
    Mount::new(pin, events, cursor)
        .drive(client, &frames, None)
        .await
}

fn decode(receipt: &J, pin: &J, salt: &[u8; 32], status: Status) -> Result<Option<(J, Frame)>> {
    let mut result = None;
    for edit in receipt["edits"].as_array().ok_or("Missing edits")? {
        match edit["op"].as_str() {
            Some("place") => continue,
            Some("update") if edit["removed"] == json!([]) => {}
            _ => return Err("View withdrawn".into()),
        }
        let fields = edit["fields"].as_object().ok_or("Missing root")?;
        if fields.len() != 1 {
            return Err("Unexpected row".into());
        }
        let (root, next) = Frame::decode(
            fields.values().next().ok_or("No node")?,
            pin,
            receipt,
            salt,
            status == Status::Current,
        )?;
        if pin["slot"] == "[UI.widget]"
            && (status == Status::Stored
                || root["kind"] != "widget-stack"
                || !next.controls.is_empty())
        {
            return Err("Expected a read-only widget".into());
        }
        if result.replace((root, next)).is_some() {
            return Err("Multiple roots".into());
        }
    }
    if result.is_none() && receipt["status"] == "first" {
        return Err("View withdrawn".into());
    }
    Ok(result)
}

#[cfg(test)]
mod surface_tests {
    use super::*;

    #[test]
    fn retained_controls_are_inert_and_live_leases_have_distinct_bindings() -> Result<()> {
        let pin = json!({"slot":"[UI.android]"});
        let button = json!({"0":"select","1":false,"2":"go","3":"android-button",
                            "4":2,"5":"","6":"Read","7":48});
        let packet =
            json!({"status":"first","edits":[{"op":"update","removed":[],"fields":{"0":button}}]});
        let (stored, inactive) = decode(&packet, &pin, &[0; 32], Status::Stored)?.unwrap();
        assert_eq!(stored["action"], "");
        assert!(inactive.controls.is_empty());
        let (before, _) = decode(&packet, &pin, &[1; 32], Status::Current)?.unwrap();
        let (after, current) = decode(&packet, &pin, &[2; 32], Status::Current)?.unwrap();
        assert_ne!(before["action"], after["action"]);
        assert!(
            !current
                .controls
                .contains_key(before["action"].as_str().unwrap())
        );
        let (_, query) = surface_query(&pin, 48).unwrap();
        assert_eq!(query.count, Some(1));
        assert_ne!(
            query.parameters,
            surface_query(&pin, 0).unwrap().1.parameters
        );
        let widget = json!({"slot":"[UI.widget]"});
        assert!(surface_query(&widget, 0).is_none());
        assert!(decode(&packet, &widget, &[1; 32], Status::Stored).is_err());
        Ok(())
    }

    #[test]
    fn only_a_stale_receipt_requests_a_fresh_review() -> Result<()> {
        let busy = ClientError::Busy {
            message: "Moving".into(),
            retry_after_ms: Some(50),
        };
        assert!(matches!(decision(Err(busy.into()))?, Decision::Busy));
        assert!(matches!(
            decision(Ok(json!({"status":"busy"})))?,
            Decision::Busy
        ));
        let stale = ClientError::Protocol("StaleRender".into());
        assert!(matches!(
            decision(Err(stale.into()))?,
            Decision::StaleRender
        ));
        assert!(matches!(
            decision(Ok(json!({"status":"refused"})))?,
            Decision::Refused
        ));
        assert!(matches!(
            decision(Ok(json!({"status":"withheld"})))?,
            Decision::Committed
        ));
        assert!(decision(Err(ClientError::Protocol("Unknown".into()).into())).is_err());
        Ok(())
    }

    #[test]
    fn empty_baseline_withdraws_previous_controls() {
        let baseline = json!({"status":"first","edits":[]});
        assert!(decode(&baseline, &J::Null, &[1; 32], Status::Current).is_err());
        let delta = json!({"status":"delta","edits":[]});
        assert!(
            decode(&delta, &J::Null, &[1; 32], Status::Current)
                .unwrap()
                .is_none()
        );
    }
}
