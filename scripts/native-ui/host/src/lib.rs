//! A session shares a signed lease. Each surface owns its current frame and controls.
mod ffi;
mod frame;
mod frames;
#[cfg(test)]
mod refusals;
mod widget;
pub use frames::Frames;

use commonfabric_core_client::{
    Address, Client, ClientError, Credentials, FollowHandle, Journal, Read, Result, parse_lenient,
    random,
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
}

struct Surface {
    pin: J,
    events: channel::Receiver<J>,
    frames: frames::Publisher,
    focus: u64,
    exit: oneshot::Receiver<()>,
}

impl Session {
    pub fn open(base: &Path) -> io::Result<Self> {
        let env: J = serde_json::from_slice(&fs::read(base.join("session.json"))?)?;
        let (open, requests) = channel::channel(16);
        let root = base.to_owned();
        thread::Builder::new()
            .name("fabric-ui".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                if run_session(root, env, requests).is_err() {
                    eprintln!("Native session ended")
                }
            })?;
        Ok(Self {
            base: base.to_owned(),
            open,
        })
    }

    pub fn surface(&self, app: &str, target: &str) -> io::Result<Stream> {
        self.surface_at(app, target, 0)
    }

    pub fn surface_at(&self, app: &str, target: &str, focus: u64) -> io::Result<Stream> {
        if focus > 9007199254740991 || (target == "widget" && focus != 0) {
            return Err(io::Error::other("Invalid starting item"));
        }
        if app.is_empty() || !app.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(io::Error::other("Invalid app"));
        }
        let slot = match target {
            "web" => "webPanel",
            "android" => "[UIandroid]",
            "widget" => "[UIwidget]",
            "terminal" => "[UIterminal]",
            "swiftUI" => "[UIswift]",
            _ => return Err(io::Error::other("Invalid platform")),
        };
        let pin: J =
            serde_json::from_slice(&fs::read(self.base.join(format!("{app}-{target}.json")))?)?;
        if pin["slot"] != slot {
            return Err(io::Error::other("Unexpected slot"));
        }
        let (tx, frames) = frames::channel();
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
        self.dispatch(json!({"action":n["action"],"value":n["value"],"text":text}))
    }
    fn dispatch(&self, event: J) -> io::Result<()> {
        self.events
            .try_send(event)
            .map_err(|_| io::Error::other("Control unavailable"))
    }
}

fn run_session(base: PathBuf, env: J, mut requests: channel::Receiver<Surface>) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    tokio::task::LocalSet::new().block_on(&rt, async {
        let backend = Remote(connect(&base, &env, None).await?);
        while let Some(surface) = requests.recv().await {
            let client = backend.clone();
            tokio::task::spawn_local(async move {
                let result = drive(
                    client,
                    surface.pin,
                    surface.events,
                    surface.frames,
                    surface.focus,
                );
                tokio::select! {
                    _ = surface.exit => (),
                    outcome = result => {
                        if outcome.is_err() {
                            eprintln!("Native subscription ended")
                        }
                    },
                }
            });
        }
        Ok(())
    })
}

async fn connect(
    base: &Path,
    env: &J,
    scope: Option<commonfabric_core_identity::Scope>,
) -> Result<Client> {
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
    async fn follow(&mut self, address: &Address, cursor: u64, widget: bool) -> Result<Self::Feed>;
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
}

impl Backend for Remote {
    type Feed = Subscription;
    async fn follow(
        &mut self,
        address: &Address,
        cursor: u64,
        widget: bool,
    ) -> Result<Subscription> {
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
        })
    }
    async fn next(&mut self, feed: &mut Subscription) -> Result<(J, Status)> {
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

fn committed(reply: Result<J>) -> Result<bool> {
    match reply.map_err(ClientError::classify) {
        Ok(reply) => match reply["status"].as_str() {
            Some("committed" | "withheld") => Ok(true),
            Some("rejected" | "refused") => Ok(false),
            _ => Err("Unknown action outcome".into()),
        },
        Err(e)
            if e.is_refused()
                || matches!(&e,ClientError::Protocol(reason) if reason=="StaleRender") =>
        {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

async fn drive(
    mut client: impl Backend,
    pin: J,
    mut events: channel::Receiver<J>,
    frames: frames::Publisher,
    mut cursor: u64,
) -> Result<()> {
    let address = parse_lenient(pin["follow"].as_str().ok_or("Missing view")?, None)?;
    let salt = random::<32>()?;
    let trace = |op: &str, id: u64| {
        if std::env::var_os("LAB_TRACE").is_some() {
            eprintln!("{op} {id}")
        }
    };

    let mut generation = 0;
    loop {
        generation += 1;
        trace("follow", generation);
        let mut stream = client
            .follow(&address, cursor, pin["slot"] == "[UIwidget]")
            .await?;
        let mut snapshot = J::Null;
        let mut frame = Frame::default();
        loop {
            let event = tokio::select! {
                biased;
                packet = client.next(&mut stream) => {
                    let (receipt,status) = packet?;
                    trace(receipt["status"].as_str().ok_or("Missing status")?, generation);
                    if let Some((root,next)) = decode(&receipt,&pin,&salt,status)? {
                        frame = next;
                        snapshot = json!({"root":root, "cursor":generation,
                            "status": if status==Status::Stored {"stored"} else {"current"}});
                        frames.publish(snapshot.clone())?;
                    }
                    continue;
                }
                event = events.recv() => event,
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
            let reply = match action {
                Action::Select => {
                    cursor = *value;
                    trace("cancel", generation);
                    client.unfollow(stream).await?;
                    break;
                }
                Action::Call(addr, args) => {
                    let mut args = args.clone();
                    if fill(&mut args, &event, &pin["viewer"]).is_err() {
                        continue;
                    }
                    trace("call", generation);
                    client.call(&parse_lenient(addr, None)?, args).await
                }
                Action::Gesture(addr, review) => {
                    trace("gesture", generation);
                    client
                        .mounted_gesture(&parse_lenient(addr, None)?, review, &pin)
                        .await
                }
            };
            if !committed(reply)? {
                let mut notice = snapshot.clone();
                notice["actionError"] = json!("Action refused");
                frames.publish(notice)?;
                continue;
            }
            frame.controls.remove(token);
            trace("committed", generation);
        }
    }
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
        if pin["slot"] == "[UIwidget]"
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
    Ok(result)
}
