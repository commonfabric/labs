//! Checks when a session gets the answer to its event, and what it gets if it
//! ends while the server still runs the event or sends its changes to others.

use super::*;
use crate::{
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    directory::{CreationPolicy, Directory},
    exec_core::fixture,
    protocol::{Outcome, ReadOptions, ReasonClass, SubscribeMessage, ViewWindow},
};
use commonfabric_core_abi::session::{ClientKind, Closing, Control};
use commonfabric_core_client::{
    Client, Condition, Credentials, Entity, Journal, Save, SourceBundle, at, parse_lenient,
};
use commonfabric_core_identity::{Delegation, Kind, Revocation, Scope, Target};
use commonfabric_core_ir::plan::PlanHash;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use socket::{LIMIT, Socket, key};
use std::{sync::mpsc as channel, thread, time::Duration};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

#[allow(dead_code)]
#[expect(
    clippy::duplicate_mod,
    reason = "Shares the loopback protocol with the directory tests"
)]
#[path = "socket.rs"]
mod socket;

/// Each press adds an exclamation mark to the title.
const PAGE: &str = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={title:Default<string,"Page">};
const press=handler<{},State>((_,s)=>{s.title=`${s.title}!`;});
export const Page=pattern((s:PatternState<State>)=>({press:press(s),title:s.title}));
"#;

/// One session with the page open.
struct Viewer {
    socket: Socket,
    peer: Arc<Peer>,
}

/// A page that its author and a visitor have open. The author's session acts
/// through a delegation, which `withdraw` revokes.
struct Opened {
    shared: Arc<Shared>,
    space: SpaceId,
    instance: SpaceId,
    press: u32,
    plan: PlanHash,
    author: Viewer,
    visitor: Viewer,
    sessions: crate::lifecycle::Sessions,
    link: Delegation,
    stop: CancellationToken,
    server: tokio::task::JoinHandle<HostResult<()>>,
    _files: [tempfile::TempDir; 2],
}

async fn open() -> HostResult<Opened> {
    let data = tempfile::tempdir()?;
    let public = tempfile::tempdir()?;
    let policy = CreationPolicy {
        default: Some(5),
        ..Default::default()
    };
    let directory = Directory::open(data.path(), policy)?;
    let shared = directory.shared.clone();
    let auth = Auth::new(key(99), Default::default())?;
    let sessions = auth.sessions();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("ws://{}", listener.local_addr()?);
    let stop = CancellationToken::new();
    let server = tokio::spawn(crate::http::serve(
        listener,
        public.path().into(),
        auth,
        directory,
        CompileConfig {
            mode: CompileMode::InProcess,
            ..Default::default()
        },
        stop.clone().cancelled_owned(),
    ));
    let credentials = Credentials {
        signer: key(1),
        chain: vec![],
        scope: None,
        deployment: Some(key(99).did().clone()),
    };
    let journal = Journal(data.path().join("journal"));
    let mut client = Client::connect(&endpoint, Arc::new(credentials), journal, None).await?;
    // Only the server of a person's home knows whether a delegation still holds.
    let home = client.create(true, None, [9; 32]).await?;
    assert_eq!(home["status"], "committed", "{home}");
    let created = client.create(false, None, [10; 32]).await?;
    let base = parse_lenient(created["space_instance"].as_str().unwrap(), None)?;
    let save = Save {
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), PAGE.into())].into(),
            lock: None,
        },
        condition: Condition::First,
        check: false,
        update_lock: false,
        edits: vec![],
        event_id: [11; 32],
    };
    let saved = client.send_save(&base, save).await?;
    assert_eq!(saved["status"], "committed", "{saved}");
    let verb = at(&base, Entity::SpaceInstance, vec!["instantiate".into()])?;
    let args = json!({"lineage":saved["lineage"],"bindings":{},"root":false});
    let made = client
        .call(&verb, args, [12; 32], &mut |_| Ok(false))
        .await?;
    assert_eq!(made["status"], "committed", "{made}");
    let page = parse_lenient(made["instance"].as_str().unwrap(), None)?;
    let Some(Entity::Row(instance)) = page.entity() else {
        panic!("{made}")
    };
    let space = commonfabric_core_client::space(&page)?;
    let interface = client.describe_labeled(&page).await?;
    let export = |name| {
        let mut exports = interface.exports.iter();
        exports.find(|e| e.name == name).unwrap().id
    };

    let start = crate::lifecycle::now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        Kind::Represents,
        Scope::ALL,
        start,
        Some(start + 600_000),
    )
    .unwrap();
    let subscribe = SubscribeMessage {
        sub_id: 1,
        request_id: 41,
        space: space.to_vec(),
        instance: instance.to_vec(),
        view: export("title"),
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    }
    .encode_read(&ReadOptions::default())
    .unwrap();
    let view = async |signer, chain: &[Vec<u8>]| -> HostResult<Viewer> {
        let url = format!("{endpoint}/ws");
        let (mut socket, token) =
            socket::open_with_chain(url, signer, ClientKind::Row, chain).await;
        socket
            .send(Message::Binary(subscribe.clone().into()))
            .await?;
        let first = timeout(LIMIT, socket::receive(&mut socket)).await?;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let turn = shared.turn(space).await?;
        let live = turn.slot.live.as_ref().unwrap();
        let mut peers = live.subscribers.values().filter_map(|s| s.peer.upgrade());
        let peer = peers.find(|p| p.token == token).unwrap();
        Ok(Viewer { socket, peer })
    };
    let author = view(4, &[link.encode().unwrap()]).await?;
    let visitor = view(1, &[]).await?;
    let (instance, press, plan) = (*instance, export("press"), interface.plan_hash);
    Ok(Opened {
        shared,
        space,
        instance,
        press,
        plan,
        author,
        visitor,
        sessions,
        link,
        stop,
        server,
        _files: [data, public],
    })
}

impl Opened {
    fn event(&self, nonce: u8) -> Message {
        let event = ClientMessage::Event(EventMessage {
            space: self.space.to_vec(),
            instance: self.instance.to_vec(),
            handler: self.press,
            client_event_id: vec![nonce; 32],
            plan: Some(self.plan.0),
            created_at_ms: crate::lifecycle::now() as f64,
            arguments: commonfabric_core_protocol::argument::encode_arguments(&Default::default())
                .unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        });
        Message::Binary(event.encode().unwrap().into())
    }

    async fn press(&mut self, nonce: u8) {
        let event = self.event(nonce);
        self.author.socket.send(event).await.unwrap();
    }

    /// Returns when the event of the author waits for the turn of the space.
    async fn queued(&self) {
        let waits = async {
            loop {
                let queued = {
                    let lanes = self.shared.pending.lock().unwrap();
                    lanes.get(&self.space).is_some_and(|l| !l.queue.is_empty())
                };
                if queued {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        timeout(LIMIT, waits).await.expect("the event is admitted");
    }

    fn withdraw(&self) {
        let id = Target::Id(self.link.id);
        let revocation = Revocation::sign(&key(1), key(1).did().clone(), id).unwrap();
        self.sessions.end_revoked(&[revocation]);
    }

    async fn stop(self) -> HostResult<()> {
        drop((self.author, self.visitor));
        self.stop.cancel();
        self.server.await?
    }
}

impl Viewer {
    async fn bytes(&mut self) -> Vec<u8> {
        let message = timeout(LIMIT, self.socket.next()).await;
        let message = message.expect("a message in time").unwrap().unwrap();
        message.into_data().to_vec()
    }

    async fn frame(&mut self) -> FrameMessage {
        let bytes = self.bytes().await;
        match ServerMessage::decode(&bytes) {
            Ok(ServerMessage::Frame(frame)) => frame,
            other => panic!("Expected a frame, got {other:?}"),
        }
    }

    /// Returns the frame that answers the event `nonce`.
    async fn answer(&mut self, nonce: u8) -> FrameMessage {
        loop {
            let frame = self.frame().await;
            if let Some(reply) = frame.outcomes.first() {
                assert_eq!(reply.client_event_id, [nonce; 32]);
                return frame;
            }
        }
    }

    /// Returns the first frame that shows `title`.
    async fn shown(&mut self, title: &str) -> FrameMessage {
        loop {
            let frame = self.frame().await;
            if shows(&frame, title) {
                return frame;
            }
        }
    }

    async fn closing(&mut self) -> Closing {
        let bytes = self.bytes().await;
        match Control::decode(&bytes) {
            Some(Control::Closing { reason, .. }) => reason,
            _ => panic!("Expected closing, got {:?}", ServerMessage::decode(&bytes)),
        }
    }
}

fn shows(frame: &FrameMessage, title: &str) -> bool {
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    let title = commonfabric_core_store::schema::Value::text(&title.into());
    frame.deltas.iter().any(|delta| {
        let rows = decode_projection(&delta.delta, true).unwrap();
        rows.values()
            .flatten()
            .filter_map(|edit| match edit {
                Edit::Update { fields, .. } => Some(fields),
                _ => None,
            })
            .flat_map(|fields| fields.values().flatten())
            .any(|field| field.value.as_ref() == Some(&title))
    })
}

fn committed(frame: &FrameMessage) -> bool {
    matches!(frame.outcomes[0].kind, Outcome::Committed { .. })
}

/// Keeps the server from sending a change to one session. A test that fails
/// drops `release`, which ends the thread too.
struct Blocked {
    release: channel::Sender<()>,
    thread: thread::JoinHandle<()>,
}

impl Blocked {
    fn new(peer: &Arc<Peer>) -> Self {
        let peer = peer.clone();
        let (held, ready) = channel::channel();
        let (release, wait) = channel::channel();
        let thread = thread::spawn(move || {
            let _subs = peer.subs.lock().unwrap();
            held.send(()).unwrap();
            let _ = wait.recv();
        });
        ready.recv().unwrap();
        Self { release, thread }
    }

    fn release(self) {
        drop(self.release);
        self.thread.join().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_does_not_wait_for_the_pages_of_others() -> HostResult<()> {
    let mut page = open().await?;
    let blocked = Blocked::new(&page.visitor.peer);
    page.press(31).await;
    let first = page.author.answer(31).await;
    assert!(committed(&first) && shows(&first, "Page!"), "{first:?}");

    // The next event of the session runs once the first one is complete.
    page.press(32).await;
    blocked.release();
    let second = page.author.answer(32).await;
    assert!(committed(&second) && shows(&second, "Page!!"), "{second:?}");
    assert!(second.seq > first.seq);
    page.visitor.shown("Page!!").await;

    let event = page.event(33);
    page.visitor.socket.send(event).await?;
    assert!(committed(&page.visitor.answer(33).await));
    let later = page.author.shown("Page!!!").await;
    assert!(later.outcomes.is_empty() && later.seq > second.seq);
    page.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_loses_its_authority_after_an_answer_gets_only_the_closing() -> HostResult<()>
{
    let mut page = open().await?;
    let blocked = Blocked::new(&page.visitor.peer);
    page.press(31).await;
    assert!(committed(&page.author.answer(31).await));
    page.withdraw();
    let later = ServerMessage::Frame(frame()).encode().unwrap();
    page.author.peer.send(later);
    blocked.release();
    assert_eq!(page.author.closing().await, Closing::Authority);
    page.visitor.shown("Page!").await;
    page.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_event_is_refused_when_its_session_loses_its_authority() -> HostResult<()> {
    let mut page = open().await?;
    let turn = page.shared.turn(page.space).await?;
    page.press(31).await;
    page.queued().await;
    page.withdraw();
    drop(turn);
    let refused = page.author.answer(31).await;
    assert!(
        matches!(&refused.outcomes[0].kind, Outcome::Refused { reason }
            if reason.class() == ReasonClass::ENDED),
        "{refused:?}"
    );
    assert_eq!(page.author.closing().await, Closing::Authority);

    // The title has the mark of this press alone.
    let event = page.event(32);
    page.visitor.socket.send(event).await?;
    let answer = page.visitor.answer(32).await;
    assert!(committed(&answer) && shows(&answer, "Page!"), "{answer:?}");
    page.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admitted_event_runs_when_its_session_ends_first() -> HostResult<()> {
    let mut page = open().await?;
    let turn = page.shared.turn(page.space).await?;
    page.press(31).await;
    page.queued().await;
    // The server does this when a session leaves too many messages unread.
    page.author.peer.closed.cancel();
    drop(turn);
    assert_eq!(page.author.closing().await, Closing::Restart);
    page.visitor.shown("Page!").await;
    page.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_event_gets_no_answer_when_its_session_ends_for_another_reason() -> HostResult<()>
{
    let mut page = open().await?;
    let turn = page.shared.turn(page.space).await?;
    page.press(31).await;
    page.queued().await;
    page.sessions.set_features(crate::lifecycle::Features {
        requires: vec!["later".into()],
        ..Default::default()
    });
    drop(turn);
    assert_eq!(page.author.closing().await, Closing::Features);
    // The session's authority still held, so nothing was refused by policy.
    let logged = page.author.peer.refusals_logged.get();
    assert!(logged.is_none_or(|count| count.load(Ordering::Relaxed) == 0));
    page.stop().await
}
