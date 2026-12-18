//! A host owns one signed lease and the activation state of its current frame.
mod ffi;
mod frame;
mod frames;
#[cfg(test)]
mod refusals;
pub use frames::Frames;

use commonfabric_core_client::{
    Client, Credentials, Delivery, Edit, Journal, Label, Read, Result, parse_lenient, random,
};
use commonfabric_core_identity::SigningKey;
use frame::{Action, Frame, fill};
use serde_json::{Value as J, json};
use std::{fs, io, path::Path, sync::Arc, thread};
use tokio::sync::{mpsc as channel, oneshot};
use zeroize::Zeroizing;

pub struct Stream {
    pub frames: Frames,
    events: channel::Sender<J>,
    stop: oneshot::Sender<()>,
}

impl Stream {
    pub fn open(base: &Path, app: &str, target: &str) -> io::Result<Self> {
        Self::open_at(base, app, target, 0)
    }

    pub fn open_at(base: &Path, app: &str, target: &str, focus: u64) -> io::Result<Self> {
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
        let read = |name: &str| -> io::Result<J> {
            Ok(serde_json::from_slice(&fs::read(base.join(name))?)?)
        };
        let env = read("session.json")?;
        let pin = read(&format!("{app}-{target}.json"))?;
        if pin["slot"] != slot {
            return Err(io::Error::other("Unexpected slot"));
        }
        let (tx, frames) = frames::channel();
        let (events, rx) = channel::channel(8);
        let (stop, exit) = oneshot::channel();
        let root = base.to_owned();
        thread::Builder::new()
            .name("fabric-ui".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let run = || -> Result<()> {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    tokio::task::LocalSet::new().block_on(&rt, async {
                        tokio::select! {
                            _=exit=>Ok(()),
                            result=drive(&root,env,pin,rx,tx,focus)=>result,
                        }
                    })
                };
                if run().is_err() {
                    eprintln!("Native subscription ended")
                }
            })?;
        Ok(Self {
            frames,
            events,
            stop,
        })
    }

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

async fn drive(
    base: &Path,
    env: J,
    pin: J,
    mut events: channel::Receiver<J>,
    frames: frames::Publisher,
    mut cursor: u64,
) -> Result<()> {
    let mut client = connect(base, &env, None).await?;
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
        let mut parameters = vec![1, 0, 0, 0, 3];
        parameters.extend_from_slice(&(cursor as f64).to_le_bytes());
        let mut stream = client
            .follow_handle(
                &address,
                Read {
                    count: Some(1),
                    parameters,
                    ..Read::default()
                },
            )
            .await?;
        let mut frame = Frame::default();
        loop {
            let event = tokio::select! {
                biased;
                packet = stream.labeled() => {
                    let packet = packet?;
                    if pin["slot"] == "[UIwidget]" && !public_widget(&packet) {
                        return Err("Widget requires public delivery".into());
                    }
                    let receipt = packet.json;
                    trace(receipt["status"].as_str().ok_or("Missing status")?, generation);
                    deliver(&receipt,&pin,&salt,&frames,&mut frame,generation)?;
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
                    stream.unfollow().await?;
                    break;
                }
                Action::Call(addr, args) => {
                    let mut args = args.clone();
                    if fill(&mut args, &event, &pin["viewer"]).is_err() {
                        continue;
                    }
                    trace("call", generation);
                    client
                        .call(&parse_lenient(addr, None)?, args, random()?, &mut |_| {
                            Ok(false)
                        })
                        .await?
                }
                Action::Gesture(addr, review) => {
                    trace("gesture", generation);
                    client
                        .mounted_gesture(&parse_lenient(addr, None)?, random()?, review, &pin)
                        .await?
                }
            };
            frame.controls.remove(token);
            if reply["status"] != "committed" {
                return Err("Action refused".into());
            }
            trace("committed", generation);
        }
    }
}

fn deliver(
    receipt: &J,
    pin: &J,
    salt: &[u8; 32],
    frames: &frames::Publisher,
    frame: &mut Frame,
    generation: u64,
) -> Result<()> {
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
        let (root, next) =
            Frame::decode(fields.values().next().ok_or("No node")?, pin, receipt, salt)?;
        if pin["slot"] == "[UIwidget]"
            && (root["kind"] != "widget-stack" || !next.controls.is_empty())
        {
            return Err("Expected a read-only widget".into());
        }
        *frame = next;
        frames.publish(json!({"root":root,"cursor":generation}))?;
    }
    Ok(())
}

// A launcher can retain content independently of the app. Check the final
// projection too, including nested labels introduced by the presentation.
fn public_widget(packet: &Delivery) -> bool {
    let public = |label: &Label| label.confidentiality.is_empty();
    packet.changes.values().flatten().all(|edit| match edit {
        Edit::Existence(label) => public(label),
        Edit::Update { label, fields, .. } => {
            label.as_ref().is_none_or(public)
                && fields
                    .values()
                    .flatten()
                    .all(|field| field.labels.iter().all(public))
        }
        Edit::Remove(_) | Edit::Place { .. } => true,
    })
}
