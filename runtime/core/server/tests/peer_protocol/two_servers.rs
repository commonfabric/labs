//! Two servers of one deployment, joined by streams in memory. A viewer's
//! routed session on the consumer reads a profile that the source holds.

use super::*;
use commonfabric_core_abi::{
    Core,
    describe::{Describe, Described},
    resolve::mount_delivery,
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{BOOTSTRAP_EXECUTION_PROFILE, ExecutablePlan, TemplateNode, TypeDef, ViewId},
};
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    interaction::{self, Action, Authority, Body, Event, Invocation, Signed},
    payload::{Edit, decode_projection},
    session::{ClientKind, CoreSupport},
};
use commonfabric_core_server::{
    directory::{
        remote::{ImageKey, RemoteLookup},
        sharded_path,
    },
    interconnect::{HostMsg, MAX_HOST_FRAME, StreamOpenHeader},
    peer_protocol::{
        Reader, Writer,
        consumer::{LEASE, Limits, PeerConnector, RemoteExports, Route},
    },
    protocol::{
        ClientMessage, Disposition, Outcome, ReasonClass, ServerMessage, SubscribeMessage,
        ViewWindow,
    },
};
use commonfabric_core_store::events::PrincipalId;
use futures_util::{FutureExt, StreamExt, stream::BoxStream};
use std::{io, sync::Mutex};

/// Paints a delivery for a page with the browser's core.
fn paint(core: &mut Core, message: &ServerMessage) -> Vec<u8> {
    let reply = core.deliver(&message.encode().unwrap());
    assert!(reply.starts_with(b"CRAB\x01\0"), "{}", reply.escape_ascii());
    let page = core.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat());
    assert!(page.starts_with(b"CRAB\x01\0"), "{}", page.escape_ascii());
    page
}

/// The texts a view shows before the expected one if it has no glitch.
const NOTHING: [&str; 0] = [];

/// The authority of every server of the deployment.
const AUTHORITY: &str = "peers.test";

const HOME: &str = r#"
import {pattern, handler, isUnavailable, type PatternState, type InstanceRef, type Default, type Wish}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {
    profiles: Default<Entry[], []>;
    note: Default<string, "none">;
    own?: Wish<string, "home", "name">;
};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
const write = handler<{text: string},State>(({text},s)=>{s.note=text;});
const copy = handler<Entry,State>(({profile},s)=>{s.note=profile.name;});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), write: write(s), copy: copy(s), note: s.note, own: s.own ?? "no home",
    names: s.profiles.map(row=>isUnavailable(row.profile.name) ? "syncing" : row.profile.name)
}));
"#;

/// A board that draws each instance it lists, beside its own note. It can list
/// a board.
const DRAWING: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>{row.profile}</section>)}</main>
}));
"#;

/// A board with a public text and a private one of its own. Another engine
/// prepares the page of a pattern with a text editor.
const WRITING: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default, type Text,
    type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">;
    open: Default<Text, "">; secret: Confidential<Default<Text, "">, Own>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main>
        <cf-code-editor $value={s.open}/><cf-code-editor $value={s.secret}/>
        {s.profiles.map(row=><section>{row.profile}</section>)}
    </main>
}));
"#;

/// A card that shows the name of a profile.
const CARD: &str = r#"
import {pattern, handler, isUnavailable, UI, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Card = pattern((s: PatternState<State>)=>({
    add: add(s), name: "Card",
    [UI]: <ul>{s.profiles.map(row=>
        <li>{isUnavailable(row.profile.name) ? "syncing" : row.profile.name}</li>)}</ul>
}));
"#;

/// An instance that exports no view.
const BLANK: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Blank = pattern((s: PatternState<{name: Default<string, "Bo">}>)=>({name: s.name}));
"#;

/// A profile with a view of its own.
const DRAWN: &str = r#"
import {pattern, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Profile = pattern((s: PatternState<{name: Default<string,"Ada">}>)=>({
    name: s.name, [UI]: <b>{s.name}</b>
}));
"#;

/// The root of a home that offers the first profile added to it.
const OFFERING: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: "home", card: s.profiles.at(0)?.profile
}));
"#;

/// A page that looks up the profile that the reader's home offers. One handler
/// reads it, and the other does not.
const LOOKING: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default, type Confidential,
    type Verb, type Wish} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {
    note: Confidential<Default<string, "none">, Owner>;
    card?: Wish<InstanceRef<{name: string}>, "home", "card">;
};
const write = handler<{text: string},State>(({text},s)=>{s.note=text;});
const copy = handler<{text: string},State>(({text},s)=>{
    s.note = text+(s.card===undefined ? "nothing" : s.card.name);
});
type Shown = {
    write: Verb<{text: string}>; copy: Verb<{text: string}>; note: Confidential<string, Owner>;
};
export const Page = pattern((s: PatternState<State>): Shown=>({
    write: write(s), copy: copy(s), note: s.note
}));
"#;

/// A page that shows each name twice, with a test for its reason and without.
const TWICE: &str = r#"
import {pattern, handler, isSyncing, isUnavailable, UI, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>
        <i>{isSyncing(row.profile.name) ? "syncing" : isUnavailable(row.profile.name) ? "gone" : "here"}</i>
        <b>{isSyncing(row.profile.name) ? "syncing" : row.profile.name}</b>
    </section>)}</main>
}));
"#;

/// Joins the servers. The test says where each space is, and can hold up the
/// streams.
#[derive(Default)]
struct Cluster {
    servers: Mutex<BTreeMap<String, PeerAcceptor>>,
    routes: Mutex<BTreeMap<[u8; 32], watch::Sender<Route>>>,
    /// While set, no byte passes between the servers in either direction.
    held: watch::Sender<bool>,
    /// Each stream's first request.
    opened: Mutex<Vec<Open>>,
}

impl Cluster {
    fn join(&self, name: &str, host: &Host) {
        let mut servers = self.servers.lock().unwrap();
        servers.insert(name.into(), host.peers.clone());
    }

    fn route(&self, space: [u8; 32], route: Route) {
        let mut routes = self.routes.lock().unwrap();
        let sender = routes
            .entry(space)
            .or_insert_with(|| watch::Sender::new(Route::Unknown));
        sender.send_replace(route);
    }

    fn serve(&self, space: [u8; 32], server: &str, epoch: u64) {
        let server = server.into();
        self.route(space, Route::Serving { server, epoch });
    }

    fn hold(&self, held: bool) {
        self.held.send_replace(held);
    }

    fn opened(&self) -> Vec<Open> {
        self.opened.lock().unwrap().clone()
    }
}

/// Passes frames on while the servers are not held apart.
async fn relay(
    mut from: impl tokio::io::AsyncRead + Unpin,
    mut to: impl tokio::io::AsyncWrite + Unpin,
    mut held: watch::Receiver<bool>,
) {
    while let Ok(Some(frame)) = read_frame(&mut from, interconnect::MAX_FRAME_BYTES).await {
        if held.wait_for(|held| !held).await.is_err() || write_frame(&mut to, &frame).await.is_err()
        {
            return;
        }
    }
}

/// The connector that the consumer holds.
struct Peers(Arc<Cluster>);

impl PeerConnector for Peers {
    fn routes(&self, space: [u8; 32]) -> BoxStream<'static, Route> {
        let route = {
            let mut routes = self.0.routes.lock().unwrap();
            let sender = routes
                .entry(space)
                .or_insert_with(|| watch::Sender::new(Route::Unknown));
            sender.subscribe()
        };
        futures_util::stream::unfold((route, false), |(mut route, seen)| async move {
            if seen {
                route.changed().await.ok()?;
            }
            let current = route.borrow_and_update().clone();
            Some((current, (route, true)))
        })
        .boxed()
    }

    fn connect(&self, server: String) -> BoxFuture<'static, io::Result<(Reader, Writer)>> {
        let cluster = self.0.clone();
        async move {
            let acceptor = cluster.servers.lock().unwrap().get(&server).cloned();
            let acceptor = acceptor.ok_or(io::ErrorKind::NotFound)?;
            let (near, wire) = tokio::io::duplex(1 << 20);
            let (far, source) = tokio::io::duplex(1 << 20);
            let (reader, writer) = tokio::io::split(source);
            acceptor.accept(reader, writer).await?;
            let (mut requests, replies) = tokio::io::split(wire);
            let (answers, mut asks) = tokio::io::split(far);
            tokio::spawn(relay(answers, replies, cluster.held.subscribe()));
            tokio::spawn(async move {
                let first = read_frame(&mut requests, MAX_REQUEST_BYTES).await;
                let Ok(Some(frame)) = first else { return };
                let Ok(Framed {
                    message: Request::Open(open),
                    ..
                }) = Framed::decode(&frame)
                else {
                    panic!("A peer stream starts with an open")
                };
                cluster.opened.lock().unwrap().push(open);
                let mut held = cluster.held.subscribe();
                if held.wait_for(|held| !held).await.is_ok()
                    && write_frame(&mut asks, &frame).await.is_ok()
                {
                    relay(requests, asks, held).await;
                }
            });
            let (reader, writer) = tokio::io::split(near);
            Ok((Box::new(reader) as Reader, Box::new(writer) as Writer))
        }
        .boxed()
    }

    fn wake(&self, _space: [u8; 32]) -> BoxFuture<'static, io::Result<()>> {
        async { Err(io::ErrorKind::Unsupported.into()) }.boxed()
    }
}

/// A profile that a home on the consumer can refer to.
struct Pair {
    cluster: Arc<Cluster>,
    source: Host,
    consumer: Host,
    view: Arc<RemoteExports>,
    /// The owner's session on the server that holds the profile.
    owner: Client,
    profile: Installed,
    home: Installed,
    /// The public key of the home's space, which an event names.
    space_key: Vec<u8>,
    /// The home's plan and its hash.
    plan: (ExecutablePlan, PlanHash),
}

/// Reads the plan of an instance that exports `note`, with its hash.
async fn plan_of(host: &Host, installed: &Installed) -> (ExecutablePlan, PlanHash) {
    let mut peer = host.open(OWNER, installed.space()).await;
    peer.watch(1, installed, ["note"]).await;
    let hash = peer.image().await.provider_plan_hash;
    peer.send(Request::Plan { plan_hash: hash }).await;
    let Reply::PlanData { bytes, .. } = peer.reply().await else {
        panic!("Expected a plan")
    };
    (decode_executable(&bytes).unwrap(), hash)
}

/// The public key of an instance's space, which the client that created it keeps.
fn key_of(host: &Host, installed: &Installed) -> Vec<u8> {
    let kept = format!("journal-{OWNER}/{}.space", hex::encode(installed.space()));
    std::fs::read(host.dir.path().join(kept)).unwrap()
}

impl Pair {
    /// Opens later sessions on `home`, and returns the instance they were opened on.
    async fn turn_to(&mut self, home: Installed) -> Installed {
        self.plan = plan_of(&self.consumer, &home).await;
        self.space_key = key_of(&self.consumer, &home);
        std::mem::replace(&mut self.home, home)
    }

    /// Starts with a page that looks up the profile, which `holder` has.
    async fn looking(holder: &str) -> Self {
        let mut pair = Self::start_with(holder, LOOKING, PROFILE).await;
        let mut owner = pair.consumer.client(OWNER).await;
        let root = pair.install_root(&mut owner, 60, OFFERING, true).await;
        let page = pair.turn_to(root).await;
        if holder == "consumer" {
            pair.add_in_place().await;
        } else {
            let mut session = pair.session(OWNER).await;
            pair.add(&mut session, 1).await;
        }
        pair.turn_to(page).await;
        pair
    }

    /// Presses the button of [`LOOKING`] that does not read the profile, which works,
    /// and then the one that reads it, which can be pressed again later.
    async fn press_without_the_profile(&self, session: &mut Session, n: u8) {
        let written = Argument::Text(format!("written {n}").as_str().into());
        eprintln!("TRACE press write {n}");
        self.call(session, "write", written, n).await;
        session.committed().await;
        eprintln!("TRACE press copy {n}");
        self.call(session, "copy", Argument::Text("copied ".into()), n + 1)
            .await;
        match session.outcome().await {
            Outcome::Busy { .. } => (),
            Outcome::Rejected { reason } if reason.class() == ReasonClass::Unavailable => (),
            other => panic!("{other:?}"),
        }
    }

    /// Starts with the profile on the source.
    async fn start() -> Self {
        Self::start_with("source", HOME, PROFILE).await
    }

    /// Starts with the profile on the server that `holder` names.
    async fn start_with(holder: &str, home: &str, profile: &str) -> Self {
        let cluster = Arc::new(Cluster::default());
        let view = Arc::new(RemoteExports::new(
            Arc::new(Peers(cluster.clone())),
            Limits::default(),
        ));
        let source = Host::start_with(Some(AUTHORITY), None).await;
        let consumer = Host::start_with(Some(AUTHORITY), Some(view.clone())).await;
        cluster.join("source", &source);
        cluster.join("consumer", &consumer);
        let (holds, lacks) = match holder {
            "source" => (&source, &consumer),
            "consumer" => (&consumer, &source),
            other => panic!("No server {other}"),
        };
        let mut owner = holds.client(OWNER).await;
        let profile = holds.install(&mut owner, 40, profile).await;
        cluster.serve(profile.space(), holder, 1);
        // A gate never opens a space that lives elsewhere.
        let name = profile.name().to_owned();
        lacks.gate.seen.lock().unwrap().insert(name);

        let mut local = consumer.client(OWNER).await;
        let home = consumer.install(&mut local, 10, home).await;
        grant(&mut local, &home, READER, 13).await;
        let space_key = key_of(&consumer, &home);
        let plan = plan_of(&consumer, &home).await;
        Self {
            cluster,
            source,
            consumer,
            view,
            owner,
            profile,
            space_key,
            home,
            plan,
        }
    }

    /// A session of `viewer` that a router brings to the home's space.
    async fn session(&self, viewer: u8) -> Session {
        self.session_of(viewer, &ClientKind::Row).await
    }

    async fn session_of(&self, viewer: u8, kind: &ClientKind) -> Session {
        let evidence = self.consumer.evidence(viewer);
        let (address, config) = self.consumer.router.clone();
        let endpoint = quinn::Endpoint::client(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let connecting = endpoint.connect_with(config, address, "host.test").unwrap();
        let connection = connecting.await.unwrap();
        let header = StreamOpenHeader {
            session_id: [viewer; 16],
            principal: PrincipalId(evidence.principal),
            space: self.home.name().parse().unwrap(),
            target_epoch: 1,
            binding: Some(SessionBinding {
                slot: evidence.binding.slot,
                anchor: evidence.binding.anchor,
                render_validity_ms: evidence.binding.render_validity_ms,
                public_key: Box::new(evidence.binding.public_key.as_slice().try_into().unwrap()),
            }),
            extensions: Default::default(),
        }
        .with_binding_proof(evidence.binding_proof.clone())
        .with_client_kind(kind);
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let mut session = Session {
            _endpoint: endpoint,
            _connection: connection,
            send,
            recv,
            viewer,
            binding: evidence.binding,
            sequence: 0,
        };
        // A session names only instances that the server has told it of.
        let describe = Describe {
            request_id: 3,
            space: self.home.space(),
            instance: self.home.row(),
        };
        session.send(describe.encode().unwrap()).await;
        assert!(Described::decode(&session.receive().await).is_some());
        session
    }

    /// Calls the home's verb `verb` with one argument, as client event `n`.
    async fn call(&self, session: &mut Session, verb: &str, argument: Argument, n: u8) {
        let (plan, hash) = &self.plan;
        let (id, handler) = plan
            .handlers
            .values()
            .find_map(|handler| {
                let id = handler.exported_verb?;
                (plan.interface.verbs[&id].name.current == verb.into()).then_some((id, handler))
            })
            .unwrap();
        let TypeDef::Row { fields } = &plan.types[handler.argument_row_type.0 as usize] else {
            panic!("A verb takes a row")
        };
        let field = fields.first_key_value().unwrap().0.0;
        session.sequence += 1;
        let mut signed = Signed {
            request_id: session.sequence,
            session_slot: session.binding.slot,
            space: self.space_key.clone(),
            body: Body::Invoke(Invocation {
                branch: None,
                client_event_id: vec![n; 16],
                event_seq: session.sequence.into(),
                created_at_ms: now(),
                action: Action::Event(Box::new(Event {
                    target: interaction::Target {
                        instance: self.home.row(),
                        handler: id.0,
                        owning_row: None,
                    },
                    plan_hash: hash.0,
                    after_burst_id: None,
                    sealed_burst: None,
                    arguments: encode_arguments(&[(field, argument)].into()).unwrap(),
                    dependencies: vec![],
                    session_scope_values: vec![],
                    authority: Authority::Ordinary,
                })),
            }),
            signature: vec![],
        };
        let anchor = session.binding.anchor;
        let payload = signed
            .payload(anchor, None, commonfabric_core_identity::sha256)
            .unwrap();
        let signature = key(session.viewer).try_sign_cose(&payload).unwrap();
        signed.signature = signature.to_vec();
        session.send(signed.encode().unwrap()).await;
    }

    fn reference(&self) -> Argument {
        Argument::ExternalInstance {
            space: self.profile.space(),
            instance: self.profile.row(),
        }
    }

    /// Puts the profile on the owner's home.
    async fn add(&self, session: &mut Session, n: u8) {
        self.call(session, "add", self.reference(), n).await;
        session.committed().await;
    }

    /// Puts a profile that the consumer holds on the owner's home.
    async fn add_in_place(&mut self) {
        let add = format!("{}/add", self.home.instance);
        let args = json!({"profile": self.profile.instance.to_string()});
        call(&mut self.owner, &add, args, 50).await;
    }

    /// Creates a space on the consumer whose root runs `source`. `home` makes
    /// it the home of `client`. Its events use the identifiers from `n` to
    /// `n + 3`.
    async fn install_root(
        &self,
        client: &mut Client,
        n: u8,
        source: &str,
        home: bool,
    ) -> Installed {
        // A home names the lineage of its root when it is created.
        let draft = self.consumer.save(client, &self.home.base, n, source);
        let draft = draft.await;
        let lineage: [u8; 32] = hex::decode(draft["lineage"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let created = client.create(home, Some(lineage), [n + 1; 32]).await;
        let created = created.unwrap();
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None).unwrap();
        let owner = did(&id(OWNER));
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("OWNER", &owner))].into(),
                lock: Some(draft["lock"].as_str().unwrap().into()),
            },
            condition: Condition::First,
            check: false,
            update_lock: false,
            edits: vec![],
            event_id: [n + 2; 32],
        };
        let saved = client.send_save(&base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        let mut args = json!({"lineage": draft["lineage"], "bindings": {}, "root": true});
        if home {
            args["initial"] = json!(hex::encode(b"[]"));
        }
        let reply = call(client, &format!("{base}/instantiate"), args, n + 3).await;
        Installed {
            instance: parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap(),
            base,
        }
    }

    /// Opens the view of the names in `session`.
    async fn follow(&self, session: &mut Session) {
        self.follow_view(session, "names").await;
    }

    async fn follow_view(&self, session: &mut Session, name: &str) {
        let mut outputs = self.plan.0.interface.outputs.iter();
        let view = outputs
            .find(|(_, output)| output.name.current == name.into())
            .unwrap()
            .0;
        self.open(session, *view).await;
    }

    /// Opens the home's page as a browser does.
    async fn open_page(&self) -> Session {
        let browser = ClientKind::Engine(CoreSupport {
            formats: vec![1],
            profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
        });
        let mut session = self.session_of(OWNER, &browser).await;
        let mut templates = self.plan.0.templates.values();
        let page = templates
            .find(|template| {
                matches!(&template.root, TemplateNode::Element { tag, .. } if *tag == "main".into())
            })
            .unwrap();
        self.open(&mut session, page.view).await;
        session
    }

    /// Opens the home's page as a browser does, and expects the views of
    /// `instances`, and no other, in its first screen.
    async fn draws(&self, instances: &[&Address]) {
        let mut session = self.open_page().await;
        loop {
            let message = session.receive().await;
            match ServerMessage::decode_positioned(&message).unwrap().0 {
                ServerMessage::First(mut first) => {
                    first.seq = 1;
                    paint(&mut Core::default(), &ServerMessage::First(first.clone()));
                    let tables = first.dictionaries.identifiers;
                    let drawn = mount_delivery(&tables, false).unwrap();
                    assert_eq!(drawn.windows.len(), instances.len());
                    for instance in instances {
                        let Some(Entity::Row(row)) = instance.entity() else {
                            panic!("{instance}")
                        };
                        assert!(drawn.ids.contains(row), "No view of {instance}");
                    }
                    return;
                }
                ServerMessage::Refusal(refusal) => panic!("No page: {:?}", refusal.reason),
                _ => {}
            }
        }
    }

    /// Creates an instance of `source` in the home's space.
    async fn neighbor(&self, owner: &mut Client, n: u8, source: &str) -> Address {
        let base = &self.home.base;
        let saved = self.consumer.save(owner, base, n, source).await;
        let args = json!({"lineage": saved["lineage"], "bindings": {}, "root": false});
        let reply = call(owner, &format!("{base}/instantiate"), args, n + 1).await;
        parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap()
    }

    async fn open(&self, session: &mut Session, view: ViewId) {
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 9,
            space: self.home.space().to_vec(),
            instance: self.home.row().to_vec(),
            view: view.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        session.send(subscribe.encode().unwrap()).await;
    }

    async fn rename(&mut self, n: u8) {
        let rename = format!("{}/rename", self.profile.instance);
        call(&mut self.owner, &rename, json!({}), n).await;
    }

    async fn stop(self) {
        drop(self.owner);
        self.consumer.stop().await;
        self.source.stop().await;
    }
}

/// One routed session.
struct Session {
    _endpoint: quinn::Endpoint,
    _connection: quinn::Connection,
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    viewer: u8,
    binding: Binding,
    /// How many events it has signed.
    sequence: u32,
}

impl Session {
    async fn send(&mut self, message: Vec<u8>) {
        write_frame(&mut self.send, &message).await.unwrap();
    }

    async fn receive(&mut self) -> Vec<u8> {
        let frame = timeout(LIMIT, read_frame(&mut self.recv, MAX_HOST_FRAME)).await;
        let frame = frame.unwrap().unwrap().expect("The session ended");
        match HostMsg::decode(&frame).unwrap() {
            HostMsg::Crab(message) => message,
            other => panic!("{other:?}"),
        }
    }

    async fn next(&mut self) -> ServerMessage {
        let message = self.receive().await;
        ServerMessage::decode_positioned(&message).unwrap().0
    }

    /// The outcome of the next event that settles.
    async fn outcome(&mut self) -> Outcome {
        loop {
            if let ServerMessage::Frame(frame) = self.next().await {
                let mut settled = frame.replies.into_iter().chain(frame.outcomes);
                if let Some(event) = settled.next() {
                    return event.kind;
                }
            }
        }
    }

    async fn committed(&mut self) {
        match self.outcome().await {
            Outcome::Committed { .. } => (),
            Outcome::Receipt(receipt)
                if matches!(receipt.disposition, Disposition::Committed { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    async fn rejected(&mut self) -> ReasonClass {
        match self.outcome().await {
            Outcome::Rejected { reason } => reason.class(),
            other => panic!("{other:?}"),
        }
    }

    /// Reads updates of the followed view until one shows `name`. Returns the
    /// other texts that it showed first.
    async fn shows(&mut self, name: &str) -> Vec<String> {
        let mut before = vec![];
        loop {
            let (rows, delta) = match self.next().await {
                ServerMessage::First(first) => (first.rows, false),
                ServerMessage::Frame(mut frame) if !frame.deltas.is_empty() => {
                    (frame.deltas.remove(0).delta, true)
                }
                _ => continue,
            };
            for edit in decode_projection(&rows, delta).unwrap().values().flatten() {
                let Edit::Update { fields, .. } = edit else {
                    continue;
                };
                for field in fields.values().flatten() {
                    if let Some(Value::Text(bytes)) = &field.value {
                        let text = String::from_utf8(bytes.clone()).unwrap();
                        if text == name {
                            return before;
                        }
                        before.push(text);
                    }
                }
            }
        }
    }
}

/// A page in the browser's core.
#[derive(Default)]
struct Page {
    core: Core,
    received: u64,
}

impl Page {
    /// Paints updates of the page until one paints `text`.
    async fn shows(&mut self, session: &mut Session, text: &str) {
        let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        loop {
            let mut message = session.next().await;
            self.received += 1;
            match &mut message {
                ServerMessage::First(first) => first.seq = self.received,
                ServerMessage::Frame(frame) => frame.seq = self.received,
                ServerMessage::Refusal(refusal) => panic!("No page: {:?}", refusal.reason),
                _ => {
                    self.received -= 1;
                    continue;
                }
            }
            let painted = paint(&mut self.core, &message);
            if painted.windows(text.len()).any(|part| part == text) {
                return;
            }
        }
    }
}

/// XSPACE-66, T-XSPACE-19. An event that names a remote instance waits for it
/// while others commit, and the view then shows the remote value.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_reads_a_profile_that_another_server_holds() {
    let pair = Pair::start().await;
    pair.cluster.hold(true);
    let (mut first, mut second) = (pair.session(OWNER).await, pair.session(OWNER).await);
    pair.call(&mut first, "add", pair.reference(), 1).await;
    let text = Argument::Text("written".into());
    pair.call(&mut second, "write", text, 2).await;
    second.committed().await;
    pair.cluster.hold(false);
    first.committed().await;

    pair.follow(&mut second).await;
    second.shows("Ada").await;
    // XSPACE-59. The source learns which space the read came from.
    let opened = pair.cluster.opened();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].space, pair.profile.space());
    assert_eq!(opened[0].visited_path, [pair.home.space()]);

    // A handler can store the reference but not read through it.
    pair.call(&mut first, "copy", pair.reference(), 3).await;
    assert_eq!(first.rejected().await, ReasonClass::Unavailable);
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_on_the_source_updates_the_view_on_the_consumer() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.follow(&mut session).await;
    session.shows("Ada").await;
    pair.rename(20).await;
    // The view never goes back to waiting in between.
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// Two viewers read one space over two streams, which reach a commit at
/// different times. Neither view waits for the other's stream.
#[tokio::test(flavor = "multi_thread")]
async fn viewers_at_different_cuts_of_one_space_do_not_disturb_each_other() {
    let mut pair = Pair::start().await;
    grant(&mut pair.owner, &pair.profile, READER, 20).await;
    let mut owner = pair.session(OWNER).await;
    let mut reader = pair.session(READER).await;
    pair.add(&mut owner, 1).await;
    pair.follow(&mut owner).await;
    owner.shows("Ada").await;
    // A commit that changes no export leaves the owner's image where it is,
    // and the reader's first image is newer.
    let visit = format!("{}/visit", pair.profile.instance);
    call(&mut pair.owner, &visit, json!({}), 21).await;
    pair.follow(&mut reader).await;
    reader.shows("Ada").await;
    pair.rename(22).await;
    assert_eq!(owner.shows("Grace").await, NOTHING);
    assert_eq!(reader.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// XSPACE-24, XSPACE-25. Without renewals the value goes, although the source
/// said nothing. The next answer brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn a_value_that_is_not_renewed_disappears_when_its_lease_ends() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.follow(&mut session).await;
    session.shows("Ada").await;
    pair.cluster.hold(true);
    let held = std::time::Instant::now();
    pair.rename(20).await;
    assert_eq!(session.shows("syncing").await, NOTHING);
    let shown = held.elapsed();
    // A renewal can have been answered just before, but not long before.
    assert!(shown <= LEASE + Duration::from_secs(3), "{shown:?}");
    assert!(shown >= LEASE / 2, "{shown:?}");
    pair.cluster.hold(false);
    session.shows("Grace").await;
    pair.stop().await;
}

/// XSPACE-49, ADDR-15. A viewer who loses access sees nothing at once, and a
/// new grant is noticed without the viewer doing anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_revocation_on_the_source_empties_the_view_on_the_consumer() {
    let mut pair = Pair::start().await;
    let mut owner = pair.session(OWNER).await;
    let mut reader = pair.session(READER).await;
    pair.add(&mut owner, 1).await;
    // Not a member of the profile's space yet.
    pair.follow(&mut reader).await;
    reader.shows("syncing").await;
    grant(&mut pair.owner, &pair.profile, READER, 20).await;
    reader.shows("Ada").await;

    pair.follow(&mut owner).await;
    owner.shows("Ada").await;
    let args = json!({"subject": hex::encode(id(READER))});
    let revoke = format!("{}/revoke", pair.profile.base);
    let revoked = std::time::Instant::now();
    administer(&mut pair.owner, &revoke, args, 21).await;
    reader.shows("syncing").await;
    // It did not take a lease to end.
    let took = revoked.elapsed();
    assert!(took < LEASE / 2, "{took:?}");

    // The owner's own stream goes on. The revocation relabeled its value.
    pair.rename(22).await;
    let before = owner.shows("Grace").await;
    assert!(before.iter().all(|text| text == "Ada"), "{before:?}");
    pair.stop().await;
}

/// Closes the profile's space on `from`, and takes its files to `to`. No server
/// has the space open afterwards.
async fn carry(profile: &Installed, from: &Host, to: &Host) {
    let (space, name) = (profile.space(), profile.name());
    from.gate.seal(name);
    from.spaces.evict_space(name).await.unwrap();
    for tree in ["records", "data", "restore"] {
        let place =
            |host: &Host| sharded_path(&host.dir.path().join("directory").join(tree), space);
        let (from, to) = (place(from), place(to));
        if from.exists() {
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::rename(from, to).unwrap();
        }
    }
    let journal = |host: &Host| {
        let kept = format!("journal-{OWNER}/{}.space", hex::encode(space));
        host.dir.path().join(kept)
    };
    std::fs::create_dir_all(journal(to).parent().unwrap()).unwrap();
    std::fs::copy(journal(from), journal(to)).unwrap();
    from.gate.depart(name);
}

/// Opens the profile's space on `to` at `epoch`, after [`carry`] from `from`.
/// Returns the owner's session there.
async fn open_on(profile: &mut Installed, from: &Host, to: &Host, epoch: u64) -> Client {
    let name = profile.name().to_owned();
    to.gate.seen.lock().unwrap().insert(name.clone());
    to.gate.open(&name, epoch);
    let port = |host: &Host| format!("localhost:{}", host.addr.port());
    let instance = profile.instance.to_string();
    let instance = instance.replace(&port(from), &port(to));
    profile.instance = parse_lenient(&instance, None).unwrap();
    to.client(OWNER).await
}

/// The source closes the space, its files move, and a third server opens it at
/// the next epoch.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_follows_its_source_to_another_server() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.follow(&mut session).await;
    session.shows("Ada").await;

    let next = Host::start_with(Some(AUTHORITY), None).await;
    let space = pair.profile.space();
    pair.cluster.join("next", &next);
    carry(&pair.profile, &pair.source, &next).await;
    pair.owner = open_on(&mut pair.profile, &pair.source, &next, 2).await;
    pair.cluster.serve(space, "next", 2);
    pair.rename(30).await;
    // The lease outlasted the move, so the view had no gap.
    assert_eq!(session.shows("Grace").await, NOTHING);
    let opened = pair.cluster.opened();
    assert_eq!(opened.last().unwrap().expected_epoch, 2);
    pair.stop().await;
    next.stop().await;
}

/// The view read the space in place, so no stream tells it of the move. The
/// space is parked on the way.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_follows_its_source_off_its_own_server() {
    let mut pair = Pair::start_with("consumer", HOME, PROFILE).await;
    pair.add_in_place().await;
    let mut session = pair.session(OWNER).await;
    pair.follow(&mut session).await;
    session.shows("Ada").await;
    assert!(pair.cluster.opened().is_empty());

    let space = pair.profile.space();
    pair.cluster.route(space, Route::Parked);
    carry(&pair.profile, &pair.consumer, &pair.source).await;
    // Nothing vouches for the value until a server has the space open.
    assert_eq!(session.shows("syncing").await, NOTHING);
    pair.owner = open_on(&mut pair.profile, &pair.consumer, &pair.source, 2).await;
    pair.cluster.serve(space, "source", 2);
    session.shows("Ada").await;
    pair.rename(30).await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// The view reads the space in place again as soon as its server opens it.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_follows_its_source_onto_its_own_server() {
    let mut pair = Pair::start().await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.follow(&mut session).await;
    session.shows("Ada").await;

    let space = pair.profile.space();
    pair.cluster.route(space, Route::Moving);
    carry(&pair.profile, &pair.source, &pair.consumer).await;
    // The image lapses, and no stream can bring another.
    session.shows("syncing").await;
    pair.owner = open_on(&mut pair.profile, &pair.source, &pair.consumer, 2).await;
    session.shows("Ada").await;
    pair.rename(30).await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// A move that is given up opens the space where it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_opened_during_a_move_shows_its_source_once_it_reopens() {
    let mut pair = Pair::start_with("consumer", HOME, PROFILE).await;
    pair.add_in_place().await;
    let mut session = pair.session(OWNER).await;
    let name = pair.profile.name().to_owned();
    pair.consumer.gate.seal(&name);
    pair.consumer.spaces.evict_space(&name).await.unwrap();
    pair.follow(&mut session).await;
    session.shows("syncing").await;
    pair.consumer.gate.open(&name, 1);
    session.shows("Ada").await;
    pair.rename(30).await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    pair.stop().await;
}

/// Only the server that holds a home reads it for a wish. The view keeps its
/// value while the home is away, and follows the home once it is back.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_keeps_what_it_wished_from_a_home_that_is_away() {
    let pair = Pair::start().await;
    let mut owner = pair.consumer.client(OWNER).await;
    let own = pair.install_root(&mut owner, 60, PROFILE, true).await;
    let mut session = pair.session(OWNER).await;
    pair.follow_view(&mut session, "own").await;
    session.shows("Ada").await;

    let name = own.name();
    pair.consumer.gate.seal(name);
    pair.consumer.spaces.evict_space(name).await.unwrap();
    pair.consumer.gate.forget(name);
    pair.consumer.gate.open(name, 2);
    call(
        &mut owner,
        &format!("{}/rename", own.instance),
        json!({}),
        70,
    )
    .await;
    assert_eq!(session.shows("Grace").await, NOTHING);
    drop(owner);
    pair.stop().await;
}

/// LANG-114. A press does not wait for a profile that a lookup found on another
/// server, unless its handler reads it.
#[tokio::test(flavor = "multi_thread")]
async fn a_button_works_without_the_profile_that_another_server_holds() {
    let pair = Pair::looking("source").await;
    let (mut session, mut view) = (pair.session(OWNER).await, pair.session(OWNER).await);
    pair.follow_view(&mut view, "note").await;
    view.shows("none").await;
    // The server does not answer, and then it is known to be away.
    pair.cluster.hold(true);
    pair.press_without_the_profile(&mut session, 2).await;
    pair.cluster.route(pair.profile.space(), Route::Down);
    pair.press_without_the_profile(&mut session, 4).await;
    pair.press_without_the_profile(&mut session, 6).await;
    assert_eq!(view.shows("written 6").await, ["written 2", "written 4"]);
    pair.stop().await;
}

/// LANG-114. The same for a profile in a space of this server that is closed for now.
#[tokio::test(flavor = "multi_thread")]
async fn a_button_works_without_the_profile_of_a_space_that_is_away() {
    let pair = Pair::looking("consumer").await;
    let (mut session, mut view) = (pair.session(OWNER).await, pair.session(OWNER).await);
    pair.follow_view(&mut view, "note").await;
    view.shows("none").await;
    let name = pair.profile.name();
    pair.consumer.gate.seal(name);
    pair.consumer.spaces.evict_space(name).await.unwrap();
    pair.press_without_the_profile(&mut session, 2).await;
    pair.press_without_the_profile(&mut session, 4).await;
    assert_eq!(view.shows("written 4").await, ["written 2"]);
    pair.stop().await;
}

/// XSPACE-59, XSPACE-62. No stream is opened for a derivation that would come
/// back to a space it crossed, or cross too many.
#[tokio::test(flavor = "multi_thread")]
async fn a_cycle_across_servers_is_refused_without_asking() {
    use commonfabric_core_server::directory::remote::RemoteView;
    let pair = Pair::start().await;
    let evidence = Arc::new(pair.consumer.evidence(OWNER));
    let (viewer, authority) = (PrincipalId(id(OWNER)), [0; 32]);
    pair.view.admit(viewer, authority, &evidence);
    let space = pair.profile.space();
    let key = |path: Vec<[u8; 32]>| ImageKey {
        space,
        instance: Id::from_bytes(pair.profile.row()),
        viewer,
        authority,
        exports: Arc::new(names(["name"])),
        path: path.into(),
    };
    let spaces = |count| (0..count).map(|n| id(100 + n as u8)).collect::<Vec<_>>();
    let cycle = vec![pair.home.space(), space, id(100)];
    for refused in [key(cycle), key(spaces(MAX_VISITED_SPACES + 1))] {
        pair.view.need(refused.clone());
        assert!(matches!(pair.view.get(&refused), RemoteLookup::Unavailable));
    }
    assert!(pair.cluster.opened().is_empty());

    // One space fewer is within the limit, and the source answers.
    let allowed = key(spaces(MAX_VISITED_SPACES));
    pair.view.need(allowed.clone());
    let answered = async {
        while !matches!(pair.view.get(&allowed), RemoteLookup::Ready(_)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(LIMIT, answered).await.unwrap();
    assert_eq!(pair.cluster.opened().len(), 1);
    pair.stop().await;
}

/// Without a gate every space is this server's own, so no read would ever
/// leave it.
#[tokio::test]
async fn a_directory_without_a_gate_refuses_to_read_other_servers() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("public")).unwrap();
    let peers = Arc::new(Peers(Arc::default()));
    let remote = RemoteExports::new(peers, Limits::default());
    let auth = Auth::new(key(DEPLOYMENT), SessionConfig::default()).unwrap();
    let served = serve_directory(
        TcpListener::bind("127.0.0.1:0").await.unwrap(),
        dir.path().join("public"),
        auth.with_remote_view(Arc::new(remote)),
        dir.path().join("directory"),
        CreationPolicy::default(),
        Default::default(),
        std::future::pending(),
    );
    let refused = served.await.unwrap_err().to_string();
    assert!(
        refused.contains("needs a directory with a gate"),
        "{refused}"
    );
}

/// Lists `shown` on `board`, as client event `n`.
async fn show(owner: &mut Client, board: &Address, shown: &Address, n: u8) {
    let args = json!({"profile": shown.to_string()});
    call(owner, &format!("{board}/add"), args, n).await;
}

/// CLIENT-41. A profile of another space on this server does not keep the page
/// that draws it from arriving.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_that_draws_a_profile_of_another_space_arrives() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    pair.draws(&[]).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let near = pair.consumer.install(&mut owner, 40, DRAWN).await;
    show(&mut owner, &pair.home.instance, &near.instance, 50).await;
    pair.draws(&[]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. A profile of another server does not keep the page that draws it
/// from arriving.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_that_draws_a_profile_of_another_server_arrives() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    pair.draws(&[]).await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    pair.draws(&[]).await;
    pair.stop().await;
}

/// CLIENT-41. An instance without a view and one that was removed leave the
/// others drawn.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_outlives_an_instance_that_it_draws() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = &pair.home.instance;
    let removed = pair.neighbor(&mut owner, 40, DRAWN).await;
    let kept = pair.neighbor(&mut owner, 44, DRAWING).await;
    show(&mut owner, home, &removed, 50).await;
    show(&mut owner, home, &kept, 51).await;
    pair.draws(&[&removed, &kept]).await;
    let blank = pair.neighbor(&mut owner, 54, BLANK).await;
    show(&mut owner, home, &blank, 56).await;
    pair.draws(&[&removed, &kept]).await;
    let Some(Entity::Row(row)) = removed.entity() else {
        panic!("{removed}")
    };
    let args = json!({"instance": hex::encode(row)});
    let remove = format!("{}/remove", pair.home.base);
    call(&mut owner, &remove, args, 52).await;
    pair.draws(&[&kept]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. A nested place that stays empty leaves the instance around it.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_draws_a_board_that_lists_another_space() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let far = pair.consumer.install(&mut owner, 40, DRAWN).await;
    let inner = pair.neighbor(&mut owner, 44, DRAWING).await;
    show(&mut owner, &inner, &far.instance, 50).await;
    show(&mut owner, &pair.home.instance, &inner, 51).await;
    pair.draws(&[&inner]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. Boards that list each other, and themselves, are drawn once on
/// each way down.
#[tokio::test(flavor = "multi_thread")]
async fn boards_that_draw_each_other_end_somewhere() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = &pair.home.instance;
    show(&mut owner, home, home, 40).await;
    pair.draws(&[]).await;
    let other = pair.neighbor(&mut owner, 44, DRAWING).await;
    show(&mut owner, home, &other, 50).await;
    show(&mut owner, &other, home, 51).await;
    show(&mut owner, &other, &other, 52).await;
    pair.draws(&[&other]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. A card whose source is away is drawn again when only the source
/// comes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_shows_the_source_of_its_card_once_it_reopens() {
    let mut pair = Pair::start_with("consumer", DRAWING, PROFILE).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let card = pair.neighbor(&mut owner, 44, CARD).await;
    show(&mut owner, &card, &pair.profile.instance, 50).await;
    show(&mut owner, &pair.home.instance, &card, 51).await;
    let name = pair.profile.name().to_owned();
    pair.consumer.gate.seal(&name);
    pair.consumer.spaces.evict_space(&name).await.unwrap();
    let mut session = pair.open_page().await;
    let mut page = Page::default();
    page.shows(&mut session, "syncing").await;
    pair.consumer.gate.open(&name, 1);
    page.shows(&mut session, "Ada").await;
    pair.rename(30).await;
    page.shows(&mut session, "Grace").await;
    drop(owner);
    pair.stop().await;
}

/// VIEW-80, XSPACE-37. A profile on another server that no longer has a name
/// leaves the page that shows the name, and the name returns with the profile's
/// next version.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_stays_when_a_profile_of_another_server_loses_its_name() {
    let mut pair = Pair::start_with("source", TWICE, PROFILE).await;
    let base = pair.profile.base.clone();
    let saved = pair.source.save(&mut pair.owner, &base, 44, DRAWN).await;
    let args = json!({"lineage": saved["lineage"], "bindings": {}, "root": false});
    let reply = call(&mut pair.owner, &format!("{base}/instantiate"), args, 45).await;
    pair.profile.instance = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();

    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 1).await;
    let mut session = pair.open_page().await;
    let mut page = Page::default();
    page.shows(&mut session, "Ada").await;
    let without = DRAWN.replace("name: s.name, ", "");
    assert_ne!(without, DRAWN);
    let mut lock = saved["lock"].clone();
    for (revision, source, shown) in [(1, without.as_str(), "gone"), (2, DRAWN, "Ada")] {
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.into())].into(),
                lock: Some(lock.as_str().unwrap().into()),
            },
            condition: Condition::Revision(revision),
            check: false,
            update_lock: true,
            edits: vec![],
            event_id: [50 + revision as u8; 32],
        };
        let saved = pair.owner.send_save(&base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        lock = saved["lock"].clone();
        page.shows(&mut session, shown).await;
    }
    pair.stop().await;
}

/// CLIENT-41. A page with text editors draws the same instances as one without.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_with_editors_draws_the_instances_that_it_lists() {
    let pair = Pair::start_with("source", WRITING, DRAWN).await;
    pair.draws(&[]).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = &pair.home.instance;
    let far = pair.consumer.install(&mut owner, 40, DRAWN).await;
    show(&mut owner, home, &far.instance, 50).await;
    show(&mut owner, home, home, 51).await;
    pair.draws(&[]).await;
    let other = pair.neighbor(&mut owner, 44, DRAWN).await;
    show(&mut owner, home, &other, 52).await;
    pair.draws(&[&other]).await;
    let same = pair.neighbor(&mut owner, 46, WRITING).await;
    show(&mut owner, home, &same, 53).await;
    pair.draws(&[&other, &same]).await;
    drop(owner);
    pair.stop().await;
}

/// CLIENT-41. The root of a space draws the same instances as any other page,
/// with a text editor, without one, and with no field beside the list.
#[tokio::test(flavor = "multi_thread")]
async fn a_root_draws_the_instances_that_it_lists() {
    let mut pair = Pair::start_with("consumer", DRAWING, PROFILE).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let bare = DRAWING
        .replace("; note: Default<string, \"none\">", "")
        .replace("<p>{s.note}</p>", "")
        .replace("s.note", "\"none\"");
    for (source, n) in [(WRITING, 50), (DRAWING, 70), (bare.as_str(), 90)] {
        pair.home = pair.install_root(&mut owner, n, source, false).await;
        pair.plan = plan_of(&pair.consumer, &pair.home).await;
        let home = &pair.home.instance;
        let card = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        show(&mut owner, home, &pair.profile.instance, n + 6).await;
        show(&mut owner, home, &card, n + 7).await;
        pair.draws(&[&card]).await;
    }
    drop(owner);
    pair.stop().await;
}
