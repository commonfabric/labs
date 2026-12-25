//! Reads spaces over `cf-peer/1` from a real signed directory, as another
//! server would on behalf of its viewers.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;
#[path = "peer_protocol/two_servers.rs"]
mod two_servers;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::{peer::*, source::SourceBundle};
use commonfabric_core_client::{
    Address, Client, Condition, Credentials, Entity, Journal, Save, Surface, parse_lenient,
};
use commonfabric_core_exec::space_instance::Role;
use commonfabric_core_identity::{
    Delegation, DelegationId, Kind, MlDsa65Did, Role as Ceiling, Scope, SigningKey, Target,
};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, SubPlanTarget, UnavailableReason, decode_executable},
};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, did},
    directory::{CreationPolicy, remote::RemoteView},
    http::serve_directory,
    interconnect::{
        self, GateRefusal, GateTable, Interconnect, InterconnectGate, SessionBinding,
        SessionDelegation, SpaceControl, SpaceLocation, WritePermit, read_frame, write_frame,
    },
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_bytes,
    },
    peer_protocol::{PeerAcceptor, PeerSource},
};
use commonfabric_core_store::schema::Value;
use futures_util::future::BoxFuture;
use serde_json::{Value as Json, json};
use tokio::{
    io::{DuplexStream, ReadHalf, WriteHalf},
    net::TcpListener,
    sync::{oneshot, watch},
    task::JoinHandle,
    time::timeout,
};

/// Bounds a wait that only a failure would reach.
const LIMIT: Duration = Duration::from_secs(60);

/// The deployment, whose identity every client session opens on.
const DEPLOYMENT: u8 = 99;
const OWNER: u8 = 1;
const READER: u8 = 2;
const STRANGER: u8 = 3;
const DEVICE: u8 = 4;

const PROFILE: &str = r#"
import {pattern, handler, myRole, type PatternState, type Default, type Confidential, type Verb}
    from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {
    name: Default<string,"Ada">;
    visits: Default<number,0>;
    secret: Confidential<Default<string,"unpublished">, Owner>;
};
const rename = handler<void,State>((_,s)=>{s.name="Grace";});
const visit = handler<void,State>((_,s)=>{s.visits=s.visits+1;});
type Output = {
    rename: Verb<void>;
    visit: Verb<void>;
    name: string;
    role: string;
    draft: Confidential<string, Owner>;
};
export const Profile = pattern<State,Output>((s: PatternState<State>) => ({
    rename: rename(s), visit: visit(s), name: s.name, role: myRole() === "reader" ? "reader" : "other", draft: s.secret
}));
"#;

/// A text that only the helpers read.
const PARTY: &str = r#"
import {pattern, handler, type PatternState, type Principal, type Default, type Confidential,
    type UserRole, type Verb} from "@commonfabric/pattern-language";
type Helpers = readonly [UserRole<"helpers">];
type State = {helpers: Principal[]; plan: Confidential<Default<string,"">, Helpers>};
const write = handler<void,State>((_,s)=>{s.plan="a surprise";});
type Output = {write: Verb<void>; plan: Confidential<string, Helpers>};
export const Party = pattern<State,Output>((s: PatternState<State>) => ({
    write: write(s), plan: s.plan
}));
"#;

/// Exports of which two fail until `fill` runs, one from a private value.
const FAILING: &str = r#"
import {pattern, handler, type PatternState, type Default, type Confidential, type Verb}
    from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {open: Default<string,"">; secret: Confidential<Default<string,"">, Owner>};
const filled = (text: string): string => {
    if (text === "") throw new Error("empty");
    return text;
};
const fill = handler<void,State>((_,s)=>{s.open="open"; s.secret="secret";});
type Output = {
    fill: Verb<void>;
    title: string;
    shown: string;
    hidden: Confidential<string, Owner>;
};
export const Failing = pattern<State,Output>((s: PatternState<State>) => ({
    fill: fill(s), title: "Title", shown: filled(s.open), hidden: filled(s.secret)
}));
"#;

const CARD: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {entries: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.entries.push({profile});});
export const Card = pattern((s: PatternState<State>)=>({
    add: add(s), title: s.entries.map(row=>row.profile.name).at(0) ?? "Nobody"
}));
"#;

/// A pattern whose plan needs the plan of another.
const COMPOSED: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
const Shout = pattern((s: PatternState<{text: string}>) => ({loud: s.text + "!"}));
export const Composed = pattern((s: PatternState<{word: Default<string,"Ada">}>) => {
    const shout = Shout({text: s.word});
    return {name: shout.loud};
});
"#;

const FRAMED: &str = r#"
import {pattern, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
export const Framed = pattern(({page}: PatternState<{page: InstanceRef<{name: string}>}>) => ({
    ...page, heading: "Profile"
}));
"#;

fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

fn id(n: u8) -> [u8; 32] {
    key(n).did().digest()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn names<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.map(String::from).into()
}

#[derive(Default)]
struct Records(std::sync::Mutex<Vec<Target>>);

impl Revocations for Records {
    fn revoked(&self, _: &MlDsa65Did, id: DelegationId, delegate: &MlDsa65Did) -> Option<bool> {
        let records = self.0.lock().unwrap();
        Some(
            records.contains(&Target::Id(id))
                || records.contains(&Target::Delegate(delegate.clone())),
        )
    }

    fn record(&self, _: &MlDsa65Did, target: &Target) -> HostResult<()> {
        self.0.lock().unwrap().push(target.clone());
        Ok(())
    }
}

/// Opens each space at epoch 1 when a client first acts on it, because the
/// client draws a new space's key. Afterwards the test sets the table.
#[derive(Default)]
struct Gate {
    table: GateTable,
    seen: std::sync::Mutex<BTreeSet<String>>,
    /// The spaces that have moved to another server.
    moved: std::sync::Mutex<BTreeSet<String>>,
}

impl std::ops::Deref for Gate {
    type Target = GateTable;
    fn deref(&self) -> &GateTable {
        &self.table
    }
}

impl Gate {
    /// Forgets `space`, which has moved to another server.
    fn depart(&self, space: &str) {
        self.moved.lock().unwrap().insert(space.to_owned());
        self.table.forget(space);
    }
}

impl InterconnectGate for Gate {
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
        self.table.check(space, epoch)
    }

    fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
        self.table.admit_write(space, epoch)
    }

    fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
        if self.seen.lock().unwrap().insert(space.to_owned()) {
            self.table.open(space, 1);
        }
        self.table.admit_local(space)
    }

    fn changes(&self, space: &str) -> watch::Receiver<()> {
        self.table.changes(space)
    }

    fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()> {
        self.table.drained(space)
    }

    fn space_location(&self, space: &str) -> SpaceLocation {
        if self.moved.lock().unwrap().contains(space) {
            SpaceLocation::Elsewhere
        } else {
            SpaceLocation::Unknown
        }
    }
}

/// A gated directory that serves clients on a socket and peers on streams.
struct Host {
    addr: SocketAddr,
    /// The authority that sessions open at.
    authority: String,
    /// Where routers connect, and with what.
    router: (SocketAddr, quinn::ClientConfig),
    spaces: SpaceControl,
    gate: Arc<Gate>,
    records: Arc<Records>,
    peers: PeerAcceptor,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    dir: tempfile::TempDir,
}

/// An installed instance, and the space that holds it.
struct Installed {
    base: Address,
    instance: Address,
}

impl Installed {
    fn space(&self) -> [u8; 32] {
        self.name().parse::<MlDsa65Did>().unwrap().digest()
    }

    fn name(&self) -> &str {
        self.base.space().unwrap()
    }

    fn row(&self) -> [u8; 32] {
        let Some(Entity::Row(row)) = self.instance.entity() else {
            panic!("{}", self.instance)
        };
        *row
    }
}

/// The interconnect that gives the directory its gate, and the configuration
/// of a router that it trusts.
fn interconnect(gate: Arc<Gate>) -> (Interconnect, quinn::ClientConfig) {
    let generate = || rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
    let mut params = rcgen::CertificateParams::new(vec![]).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let key = generate();
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(params.self_signed(&key).unwrap().der().clone())
        .unwrap();
    let issuer = rcgen::Issuer::new(params, key);
    let issue = |name: &str, usage| {
        let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        params.extended_key_usages = vec![usage];
        let key = generate();
        let cert = params.signed_by(&key, &issuer).unwrap().der().clone();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        (vec![cert], key.into())
    };
    let (chain, key) = issue("host.test", rcgen::ExtendedKeyUsagePurpose::ServerAuth);
    let transport = interconnect::transport(1 << 20, 8 << 20, 64);
    let config = interconnect::server_config(chain, key, roots.clone(), transport).unwrap();
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let bound = Interconnect::bind(address, config, gate).unwrap();

    let provider = rustls::crypto::CryptoProvider {
        kx_groups: vec![rustls::crypto::aws_lc_rs::kx_group::SECP384R1MLKEM1024],
        ..rustls::crypto::aws_lc_rs::default_provider()
    };
    let (chain, key) = issue("router.test", rcgen::ExtendedKeyUsagePurpose::ClientAuth);
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .unwrap();
    tls.alpn_protocols = vec![interconnect::ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
    (bound, quinn::ClientConfig::new(Arc::new(crypto)))
}

impl Host {
    async fn start() -> Self {
        Self::start_with(None, None).await
    }

    /// Serves at `authority` in place of the listen address, and reads other
    /// servers through `remote`.
    async fn start_with(authority: Option<&str>, remote: Option<Arc<dyn RemoteView>>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let public = dir.path().join("public");
        std::fs::create_dir_all(&public).unwrap();
        let gate = Arc::new(Gate::default());
        let records = Arc::new(Records::default());
        let (peers, source) = PeerSource::new(key(DEPLOYMENT).did().clone());
        let (interconnect, router) = interconnect(gate.clone());
        let router = (interconnect.local_addr().unwrap(), router);
        let spaces = interconnect.spaces();
        let mut auth = Auth::new(
            key(DEPLOYMENT),
            SessionConfig {
                authority: authority.map(str::to_owned),
                delegations: Some(Policy {
                    represents_ms: 120_000,
                    reads_for_ms: 120_000,
                    acts_for_ms: 120_000,
                    revocations: records.clone(),
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .with_interconnect(interconnect)
        .with_peer_source(source);
        if let Some(remote) = remote {
            auth = auth.with_remote_view(remote);
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("directory"),
            CreationPolicy {
                creators: [(did(&id(OWNER)), 5)].into(),
                ..Default::default()
            },
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            addr,
            authority: authority.map_or_else(|| addr.to_string(), str::to_owned),
            router,
            spaces,
            gate,
            records,
            peers,
            stop,
            task,
            dir,
        }
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        timeout(LIMIT, self.task).await.unwrap().unwrap().unwrap();
    }

    async fn client(&self, n: u8) -> Client {
        Client::connect(
            // A server with another authority admits this name as well.
            &format!("ws://localhost:{}", self.addr.port()),
            Arc::new(Credentials {
                signer: key(n),
                chain: vec![],
                scope: None,
                deployment: Some(key(DEPLOYMENT).did().clone()),
            }),
            Journal(self.dir.path().join(format!("journal-{n}"))),
            None,
        )
        .await
        .unwrap()
    }

    /// Creates a space that holds an instance of `source`. Its events use the
    /// identifiers from `n` to `n + 2`.
    async fn install(&self, client: &mut Client, n: u8, source: &str) -> Installed {
        self.install_with(client, n, source, json!({})).await.0
    }

    /// Returns the lock of the instance's plan too.
    async fn install_with(
        &self,
        client: &mut Client,
        n: u8,
        source: &str,
        bindings: Json,
    ) -> (Installed, Json) {
        let created = client.create(false, None, [n; 32]).await.unwrap();
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None).unwrap();
        let saved = self.save(client, &base, n + 1, source).await;
        let args = json!({"lineage": saved["lineage"], "bindings": bindings, "root": false});
        let reply = call(client, &format!("{base}/instantiate"), args, n + 2).await;
        let instance = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();
        let lock = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
        (Installed { base, instance }, lock)
    }

    async fn save(&self, client: &mut Client, base: &Address, n: u8, source: &str) -> Json {
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("OWNER", &did(&id(OWNER))))].into(),
                lock: None,
            },
            condition: Condition::First,
            check: false,
            update_lock: false,
            edits: vec![],
            event_id: [n; 32],
        };
        let saved = client.send_save(base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        saved
    }

    /// Creates an instance of the plan in `saved` whose `page` is `provider`.
    /// The client's JSON bindings cannot name an instance.
    async fn instantiate_over(&self, provider: &Installed, saved: &Json) -> Address {
        use commonfabric_core_abi::{outcome, space::arguments};
        use commonfabric_core_exec::space_instance::SpaceVerbId;
        use commonfabric_core_server::protocol::{call::Value, *};
        use futures_util::SinkExt;
        let lock: Json = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
        let input = &lock["exports"]["active"]["input:entry#Framed.page"];
        let input = u32::try_from(input.as_u64().unwrap()).unwrap();
        let lineage = hex::decode(saved["lineage"].as_str().unwrap()).unwrap();
        let fields = [
            (1, Value::Bytes(lineage)),
            (
                2,
                Value::Record([(input, Value::Ref(provider.row()))].into()),
            ),
            (3, Value::Bool(false)),
        ];
        let Some(Entity::Row(target)) = provider.base.entity() else {
            panic!("{}", provider.base)
        };
        let event = ClientMessage::Event(EventMessage {
            space: provider.space().to_vec(),
            instance: target.to_vec(),
            handler: SpaceVerbId::Instantiate as u32,
            client_event_id: vec![22; 32],
            plan: None,
            created_at_ms: now() as f64,
            arguments: arguments(&fields.into()).unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
        });
        let mut socket = socket::authenticate(self.addr, DEPLOYMENT, OWNER).await;
        let bytes = event.encode().unwrap();
        let message = tokio_tungstenite::tungstenite::Message::Binary(bytes.into());
        socket.send(message).await.unwrap();
        let ServerMessage::Frame(frame) = socket::receive(&mut socket).await else {
            panic!("Expected the event's outcome")
        };
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("{frame:?}")
        };
        let outcome::Disposition::Committed {
            result: outcome::Shown::Value(Value::Bytes(instance)),
            ..
        } = &receipt.disposition
        else {
            panic!("{receipt:?}")
        };
        let row = Entity::Row(instance.as_slice().try_into().unwrap());
        commonfabric_core_client::at(&provider.base, row, vec![]).unwrap()
    }

    /// The evidence a router gives the consumer server for `viewer`.
    fn evidence(&self, viewer: u8) -> ForwardedSession {
        self.opened_on(viewer, &self.authority, DEPLOYMENT)
    }

    /// Evidence of a session that `viewer` opened at `authority` on `server`.
    fn opened_on(&self, viewer: u8, authority: &str, server: u8) -> ForwardedSession {
        let (signer, server) = (key(viewer), did(&id(server)));
        let (challenge, nonce) = ([0x41; 16], [0x42; 16]);
        let statement = open_bytes(&challenge, &server, authority);
        let signature = signer.try_sign_cose(&statement).unwrap();
        ForwardedSession {
            principal: id(viewer),
            binding: Binding {
                slot: 1,
                anchor: commonfabric_core_identity::session_anchor(
                    &server,
                    &challenge,
                    &nonce,
                    signer.public_key(),
                ),
                render_validity_ms: 60_000,
                public_key: signer.public_key().to_vec(),
            },
            binding_proof: SessionBinding::encode_open_proof(
                &server, authority, &challenge, &nonce, &signature,
            )
            .unwrap(),
            delegation: None,
            authority: authority.to_owned(),
        }
    }

    async fn peer(&self) -> Peer {
        let (near, far) = tokio::io::duplex(1 << 20);
        let (reader, writer) = tokio::io::split(far);
        self.peers.accept(reader, writer).await.unwrap();
        let (reader, writer) = tokio::io::split(near);
        Peer { reader, writer }
    }

    async fn open(&self, viewer: u8, space: [u8; 32]) -> Peer {
        self.open_with(self.evidence(viewer), space, 1).await
    }

    async fn open_with(&self, evidence: ForwardedSession, space: [u8; 32], epoch: u64) -> Peer {
        let mut peer = self.peer().await;
        peer.send(Request::Open(Open {
            space,
            expected_epoch: epoch,
            viewer_evidence: ViewerEvidence::ForwardedSession(Box::new(evidence)),
            visited_path: vec![id(200)],
        }))
        .await;
        peer
    }
}

async fn call(client: &mut Client, verb: &str, args: Json, n: u8) -> Json {
    let verb = parse_lenient(verb, None).unwrap();
    let reply = client
        .call(&verb, args, [n; 32], &mut |_| Ok(true))
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    reply
}

/// Calls a space verb that a person reviews before it is sent.
async fn administer(client: &mut Client, verb: &str, args: Json, n: u8) {
    let verb = parse_lenient(verb, None).unwrap();
    let reply = client
        .call_reviewed(&verb, args, [n; 32], Surface::Native, &mut |_| Ok(true))
        .await
        .unwrap()
        .json;
    assert_eq!(reply["status"], "committed", "{reply}");
}

async fn grant(client: &mut Client, installed: &Installed, person: u8, n: u8) {
    let args = json!({"subject": hex::encode(id(person)), "role": Role::Reader as u8});
    administer(client, &format!("{}/grant", installed.base), args, n).await;
}

/// The consumer server's end of one stream.
struct Peer {
    reader: ReadHalf<DuplexStream>,
    writer: WriteHalf<DuplexStream>,
}

impl Peer {
    async fn send(&mut self, request: Request) {
        let frame = Framed::from(request).encode().unwrap();
        write_frame(&mut self.writer, &frame).await.unwrap();
    }

    /// The next frame, or `None` once the source closed the stream.
    async fn frame(&mut self) -> Option<Vec<u8>> {
        timeout(
            LIMIT,
            read_frame(&mut self.reader, interconnect::MAX_FRAME_BYTES),
        )
        .await
        .unwrap()
        .unwrap()
    }

    async fn reply(&mut self) -> Reply {
        let frame = self.frame().await.expect("The stream closed");
        Framed::decode(&frame).unwrap().message
    }

    /// Every remaining frame.
    async fn rest(&mut self) -> Vec<Vec<u8>> {
        let mut frames = vec![];
        while let Some(frame) = self.frame().await {
            frames.push(frame);
        }
        frames
    }

    async fn ended(&mut self, reason: EndReason) {
        let last = Framed::from(Reply::Ended { reason }).encode().unwrap();
        assert_eq!(self.rest().await, [last]);
    }

    async fn image(&mut self) -> Image {
        match self.reply().await {
            Reply::Image(image) => *image,
            other => panic!("{other:?}"),
        }
    }

    /// The next image in which `name` is not [`Pending::Waiting`]. The stream
    /// sends an image without the field while the space it comes from is busy.
    async fn settled(&mut self, name: &str) -> Image {
        let settled = async {
            loop {
                let image = self.image().await;
                if image.pending.get(name) != Some(&Pending::Waiting) {
                    return image;
                }
            }
        };
        timeout(LIMIT, settled).await.unwrap()
    }

    async fn watch<const N: usize>(&mut self, watch_id: u64, on: &Installed, of: [&str; N]) {
        self.send(Request::Watch(Watch {
            watch_id,
            instance: on.row(),
            export_names: names(of),
            last_cut: None,
            arguments: None,
        }))
        .await;
    }

    async fn renewed(&mut self, seq: u64) -> Cut {
        self.send(Request::Renew { seq }).await;
        match self.reply().await {
            Reply::Renewed { seq: answered, cut } if answered == seq => cut,
            other => panic!("{other:?}"),
        }
    }
}

fn text(image: &Image, name: &str) -> String {
    match &image.fields[name].value {
        Some(Value::Text(bytes)) => String::from_utf8(bytes.clone()).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn refusal(watch_id: Option<u64>) -> Vec<u8> {
    Framed::from(Reply::Refused { watch_id }).encode().unwrap()
}

/// ADDR-15. The refusal says nothing about why.
#[tokio::test(flavor = "multi_thread")]
async fn t_addr_15_a_withheld_a_deleted_and_an_unknown_space_look_alike() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let private = host.install(&mut owner, 10, PROFILE).await;
    let deleted = host.install(&mut owner, 20, PROFILE).await;

    // The owner reads the second space until it is gone.
    let mut watching = host.open(OWNER, deleted.space()).await;
    watching.watch(1, &deleted, ["name"]).await;
    assert_eq!(text(&watching.image().await, "name"), "Ada");
    let reply = owner
        .delete_unshared(&deleted.base, [30; 32])
        .await
        .unwrap()
        .json;
    assert_eq!(reply["status"], "committed", "{reply}");
    assert_eq!(watching.rest().await, [refusal(None)]);

    for (case, viewer, space) in [
        ("not a member", STRANGER, private.space()),
        ("deleted", OWNER, deleted.space()),
        ("never existed", OWNER, id(150)),
    ] {
        let mut peer = host.open(viewer, space).await;
        assert_eq!(peer.rest().await, [refusal(None)], "{case}");
    }
    // The gate may keep a view of a space that has no files.
    host.gate.open(&did(&id(151)), 1);
    let mut peer = host.open(OWNER, id(151)).await;
    assert_eq!(peer.rest().await, [refusal(None)]);
    host.gate.forget(deleted.name());
    let mut peer = host.open(OWNER, deleted.space()).await;
    assert_eq!(peer.rest().await, [refusal(None)]);

    // An instance is refused for its watch alone.
    let mut peer = host.open(OWNER, private.space()).await;
    peer.watch(7, &deleted, ["name"]).await;
    assert_eq!(peer.frame().await.unwrap(), refusal(Some(7)));
    peer.watch(7, &private, ["name"]).await;
    assert_eq!(peer.image().await.watch_id, 7);
    host.stop().await;
}

/// XSPACE-19, XSPACE-50. A commit reaches the consumer without a request, and
/// so does the loss of access.
#[tokio::test(flavor = "multi_thread")]
async fn t_xspace_50_updates_and_a_revocation_are_pushed() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    grant(&mut owner, &profile, READER, 13).await;

    let mut peer = host.open(READER, profile.space()).await;
    peer.watch(1, &profile, ["name", "draft", "absent"]).await;
    let first = peer.image().await;
    assert_eq!(text(&first, "name"), "Ada");
    assert_eq!((first.watch_id, first.cut.epoch), (1, 1));
    assert_eq!(first.role, ReadRole::Reader);
    assert_eq!((first.height, first.sources.len()), (0, 0));
    // A value for its owner alone looks like an export that does not exist.
    assert_eq!(
        first.pending,
        BTreeMap::from([
            ("absent".into(), Pending::Unavailable),
            ("draft".into(), Pending::Unavailable),
        ])
    );
    // XSPACE-40. The space's readers label the value canonically.
    let audience = &first.audience_label.confidentiality;
    assert_eq!((audience.len(), audience[0].len()), (1, 2), "{audience:?}");
    assert!(
        first.fields["name"].labels[0]
            .confidentiality
            .contains(&audience[0])
    );

    let renewed = peer.renewed(1).await;
    assert_eq!(renewed, first.cut);

    call(
        &mut owner,
        &format!("{}/rename", profile.instance),
        json!({}),
        14,
    )
    .await;
    let second = peer.image().await;
    assert_eq!(text(&second, "name"), "Grace");
    assert!(second.cut.position > first.cut.position);

    // A commit that leaves the export alone moves only the renewed cut.
    call(
        &mut owner,
        &format!("{}/visit", profile.instance),
        json!({}),
        15,
    )
    .await;
    assert!(peer.renewed(2).await.position > second.cut.position);

    let args = json!({"subject": hex::encode(id(READER))});
    administer(&mut owner, &format!("{}/revoke", profile.base), args, 16).await;
    assert_eq!(peer.rest().await, [refusal(None)]);
    host.stop().await;
}

/// VIEW-80, LABEL-33. A failed value arrives with its reason. One that fails on a value
/// the reader may not read looks like an export that does not exist, whether
/// it fails or not.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_export_gives_its_reason_only_to_who_may_read_its_cause() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let failing = host.install(&mut owner, 10, FAILING).await;
    grant(&mut owner, &failing, READER, 13).await;
    let exports = ["title", "shown", "hidden"];
    let failed = |image: &Image, name: &str| {
        let field = &image.fields[name];
        assert_eq!((&field.value, field.labels.len()), (&None, 1));
        assert_eq!(field.reason, Some(UnavailableReason::Error));
    };

    let mut reader = host.open(READER, failing.space()).await;
    reader.watch(1, &failing, exports).await;
    let first = reader.image().await;
    assert_eq!(text(&first, "title"), "Title");
    failed(&first, "shown");
    let withheld = BTreeMap::from([("hidden".into(), Pending::Unavailable)]);
    assert_eq!(first.pending, withheld);
    let mut own = host.open(OWNER, failing.space()).await;
    own.watch(1, &failing, exports).await;
    failed(&own.image().await, "hidden");

    let fill = format!("{}/fill", failing.instance);
    call(&mut owner, &fill, json!({}), 14).await;
    let second = reader.image().await;
    assert_eq!(text(&second, "shown"), "open");
    assert_eq!(second.pending, withheld);
    assert_eq!(text(&own.image().await, "hidden"), "secret");
    host.stop().await;
}

/// The protocol reads as at most a reader, and has no message that writes.
#[tokio::test(flavor = "multi_thread")]
async fn an_owner_reads_as_a_reader_and_cannot_write() {
    use commonfabric_core_server::protocol::{ClientMessage, EventMessage};
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;

    let mut peer = host.open(OWNER, profile.space()).await;
    peer.watch(1, &profile, ["role", "draft"]).await;
    let image = peer.image().await;
    assert_eq!(text(&image, "role"), "reader");
    assert_eq!(text(&image, "draft"), "unpublished");

    // What the socket would accept as the owner's rename fails the stream.
    let described = owner.describe_labeled(&profile.instance).await.unwrap();
    let rename = described
        .exports
        .iter()
        .find(|export| export.name == "rename")
        .unwrap();
    let event = ClientMessage::Event(EventMessage {
        space: profile.space().to_vec(),
        instance: profile.row().to_vec(),
        handler: rename.id,
        client_event_id: vec![40; 32],
        plan: Some(described.plan_hash.0),
        created_at_ms: now() as f64,
        arguments: vec![0; 4],
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
    })
    .encode()
    .unwrap();
    write_frame(&mut peer.writer, &event).await.unwrap();
    assert!(peer.rest().await.is_empty());

    let mut peer = host.open(OWNER, profile.space()).await;
    peer.watch(1, &profile, ["name"]).await;
    let unchanged = peer.image().await;
    assert_eq!(text(&unchanged, "name"), "Ada");
    assert_eq!(unchanged.cut, image.cut);
    host.stop().await;
}

/// XSPACE-21. A server that no longer owns the space extends no lease.
#[tokio::test(flavor = "multi_thread")]
async fn t_xspace_21_a_closed_gate_ends_the_stream_instead_of_renewing() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;

    let mut renewing = host.open(OWNER, profile.space()).await;
    renewing.watch(1, &profile, ["name"]).await;
    renewing.image().await;
    renewing.renewed(1).await;
    let mut idle = host.open(OWNER, profile.space()).await;
    idle.watch(1, &profile, ["name"]).await;
    idle.image().await;

    host.gate.seal(profile.name());
    // The end may already have closed the stream.
    let renew = Framed::from(Request::Renew { seq: 2 }).encode().unwrap();
    let _ = write_frame(&mut renewing.writer, &renew).await;
    renewing.ended(EndReason::Moving).await;
    idle.ended(EndReason::Moving).await;

    let mut late = host.open(OWNER, profile.space()).await;
    late.ended(EndReason::Moving).await;
    // The answer stays the same once the gate has forgotten the moved space.
    host.gate.depart(profile.name());
    let mut late = host.open(OWNER, profile.space()).await;
    late.ended(EndReason::Moving).await;
    // Evidence comes first, so the gate tells a stranger nothing it can use.
    let mut forged = host.evidence(OWNER);
    forged.principal = id(STRANGER);
    let mut late = host.open_with(forged, profile.space(), 1).await;
    assert_eq!(late.rest().await, [refusal(None)]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_at_another_epoch_learns_the_current_one() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let mut old = host.open(OWNER, profile.space()).await;
    old.watch(1, &profile, ["name"]).await;
    old.image().await;

    host.gate.open(profile.name(), 3);
    let mismatch = EndReason::EpochMismatch {
        current_epoch: Some(3),
    };
    old.ended(mismatch).await;
    for epoch in [2, 4] {
        let evidence = host.evidence(OWNER);
        let mut peer = host.open_with(evidence, profile.space(), epoch).await;
        peer.ended(mismatch).await;
    }
    let mut peer = host
        .open_with(host.evidence(OWNER), profile.space(), 3)
        .await;
    peer.watch(1, &profile, ["name"]).await;
    assert_eq!(peer.image().await.cut.epoch, 3);
    host.stop().await;
}

/// XSPACE-17, IDENT-30. The source accepts only evidence it can verify, for
/// sessions opened on its own deployment.
#[tokio::test(flavor = "multi_thread")]
async fn t_xspace_17_unproved_evidence_gets_the_uniform_refusal() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let authority = host.addr.to_string();

    let mut named = host.evidence(STRANGER);
    named.principal = id(OWNER);
    let mut unsigned = host.evidence(OWNER);
    unsigned.binding_proof = vec![];
    let mut altered = host.evidence(OWNER);
    *altered.binding_proof.last_mut().unwrap() ^= 1;
    let mut moved = host.evidence(OWNER);
    moved.authority = "elsewhere.test".into();
    let mut key_length = host.evidence(OWNER);
    key_length.binding.public_key.pop();
    // A signature over the binding alone names no server.
    let mut nameless = host.evidence(OWNER);
    nameless.binding_proof = SessionBinding {
        slot: nameless.binding.slot,
        anchor: nameless.binding.anchor,
        render_validity_ms: nameless.binding.render_validity_ms,
        public_key: Box::new(*key(OWNER).public_key()),
    }
    .sign_proof(&key(OWNER))
    .unwrap();
    let mut garbled = host.evidence(OWNER);
    garbled.delegation = Some(vec![9]);

    for (case, evidence) in [
        ("another principal", named),
        ("no proof", unsigned),
        ("an altered proof", altered),
        ("another stated authority", moved),
        (
            "another signed authority",
            host.opened_on(OWNER, "elsewhere.test", DEPLOYMENT),
        ),
        ("another server", host.opened_on(OWNER, &authority, 98)),
        ("a short key", key_length),
        ("a proof that names no server", nameless),
        ("a malformed delegation", garbled),
    ] {
        let mut peer = host.open_with(evidence, profile.space(), 1).await;
        assert_eq!(peer.rest().await, [refusal(None)], "{case}");
    }

    let mut peer = host.peer().await;
    peer.send(Request::Open(Open {
        space: profile.space(),
        expected_epoch: 1,
        viewer_evidence: ViewerEvidence::SignedReadProof(Box::new(SignedReadProof {
            consumer_server: id(98),
            source_authority: authority,
            source_space: profile.space(),
            not_before_ms: 0,
            expires_ms: u64::MAX,
            nonce: [1; 16],
            public_key: key(OWNER).public_key().to_vec(),
            chain: vec![],
            signature: vec![0; 3309],
        })),
        visited_path: vec![],
    }))
    .await;
    assert_eq!(peer.rest().await, [refusal(None)]);
    host.stop().await;
}

/// IDENT-30. A device reads under a delegation that names this server, until
/// the delegation expires.
#[tokio::test(flavor = "multi_thread")]
async fn t_ident_30_a_delegated_session_reads_within_its_delegation() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let other = host.install(&mut owner, 20, PROFILE).await;
    let start = now() / 1000 * 1000;
    let evidence = |server: u8, scope: Scope, expires: u64| {
        let link = Delegation::issue(
            &key(OWNER),
            key(DEVICE).did().clone(),
            Some(key(server).did().clone()),
            Kind::Represents,
            scope,
            start,
            Some(expires),
        )
        .unwrap();
        ForwardedSession {
            principal: id(OWNER),
            delegation: Some(
                SessionDelegation {
                    chain: vec![link.encode().unwrap()],
                    ..Default::default()
                }
                .encode()
                .unwrap(),
            ),
            ..host.evidence(DEVICE)
        }
    };
    let bounded = Scope {
        role: Ceiling::Writer,
        spaces: commonfabric_core_identity::Covered::Only(vec![profile.name().parse().unwrap()]),
        ..Scope::ALL
    };

    let mut peer = host
        .open_with(
            evidence(DEPLOYMENT, bounded.clone(), start + 60_000),
            profile.space(),
            1,
        )
        .await;
    peer.watch(1, &profile, ["name"]).await;
    assert_eq!(text(&peer.image().await, "name"), "Ada");

    for (case, evidence, space) in [
        (
            "a delegation for another server",
            evidence(98, Scope::ALL, start + 60_000),
            profile.space(),
        ),
        (
            "a space outside the delegation",
            evidence(DEPLOYMENT, bounded, start + 60_000),
            other.space(),
        ),
        (
            "a delegation that only sends",
            evidence(
                DEPLOYMENT,
                Scope {
                    role: Ceiling::Sender,
                    ..Scope::ALL
                },
                start + 60_000,
            ),
            profile.space(),
        ),
        ("no delegation", host.evidence(DEVICE), profile.space()),
    ] {
        let mut peer = host.open_with(evidence, space, 1).await;
        assert_eq!(peer.rest().await, [refusal(None)], "{case}");
    }

    let mut brief = host
        .open_with(
            evidence(DEPLOYMENT, Scope::ALL, start + 4000),
            profile.space(),
            1,
        )
        .await;
    brief.watch(1, &profile, ["name"]).await;
    brief.image().await;
    brief.ended(EndReason::EvidenceExpired).await;

    // Another server recorded this revocation. A renewal has to find it.
    let revoked = evidence(DEPLOYMENT, Scope::ALL, start + 60_000);
    let mut peer = host.open_with(revoked.clone(), profile.space(), 1).await;
    peer.watch(1, &profile, ["name"]).await;
    peer.image().await;
    host.records
        .record(
            key(OWNER).did(),
            &Target::Delegate(key(DEVICE).did().clone()),
        )
        .unwrap();
    peer.send(Request::Renew { seq: 1 }).await;
    peer.ended(EndReason::EvidenceExpired).await;
    let mut peer = host.open_with(revoked, profile.space(), 1).await;
    assert_eq!(peer.rest().await, [refusal(None)]);
    host.stop().await;
}

/// A plan is served by content hash, and only once an image named it.
#[tokio::test(flavor = "multi_thread")]
async fn a_plan_request_answers_only_for_a_plan_an_image_named() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let mut peer = host.open(OWNER, profile.space()).await;
    peer.watch(1, &profile, ["name"]).await;
    let plan_hash = peer.image().await.provider_plan_hash;
    peer.send(Request::Plan { plan_hash }).await;
    let Reply::PlanData { bytes, .. } = peer.reply().await else {
        panic!("Expected a plan")
    };
    assert_eq!(content_hash(&bytes), plan_hash.0);

    // An installed plan that no watch names looks like one that is not here.
    peer.send(Request::Unwatch { watch_id: 1 }).await;
    peer.send(Request::Plan { plan_hash }).await;
    assert_eq!(peer.rest().await, [refusal(None)]);
    for plan_hash in [plan_hash, PlanHash([5; 32])] {
        let mut peer = host.open(OWNER, profile.space()).await;
        peer.send(Request::Plan { plan_hash }).await;
        assert_eq!(peer.rest().await, [refusal(None)]);
    }
    host.stop().await;
}

/// The consumer verifies a plan against its imports, which it can ask for only
/// once it has the plan that names them.
#[tokio::test(flavor = "multi_thread")]
async fn a_plan_request_answers_for_the_imports_of_a_plan_it_sent() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let composed = host.install(&mut owner, 10, COMPOSED).await;
    let mut peer = host.open(OWNER, composed.space()).await;
    peer.watch(1, &composed, ["name"]).await;
    let plan_hash = peer.image().await.provider_plan_hash;
    peer.send(Request::Plan { plan_hash }).await;
    let Reply::PlanData { bytes, .. } = peer.reply().await else {
        panic!("Expected a plan")
    };
    let plan = decode_executable(&bytes).unwrap();
    let imports: BTreeSet<_> = plan
        .sub_plans
        .values()
        .filter_map(|sub| match sub.target {
            SubPlanTarget::Plan { hash } => Some(hash),
            SubPlanTarget::Reference { .. } => None,
        })
        .collect();
    let import = *imports.first().expect("An import");
    peer.send(Request::Plan { plan_hash: import }).await;
    let Reply::PlanData { plan_hash, .. } = peer.reply().await else {
        panic!("Expected the import")
    };
    assert_eq!(plan_hash, import);

    // Nothing that names the import has been sent on this stream.
    let mut peer = host.open(OWNER, composed.space()).await;
    peer.watch(1, &composed, ["name"]).await;
    peer.image().await;
    peer.send(Request::Plan { plan_hash: import }).await;
    assert_eq!(peer.rest().await, [refusal(None)]);
    host.stop().await;
}

/// XSPACE-59. An export that reads another space reports the deeper cut,
/// follows its commits, and waits while it is away.
#[tokio::test(flavor = "multi_thread")]
async fn t_xspace_59_a_deeper_source_is_followed_and_waited_for() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let card = host.install(&mut owner, 20, CARD).await;
    let args = json!({"profile": profile.instance.to_string()});
    call(&mut owner, &format!("{}/add", card.instance), args, 30).await;

    let mut peer = host.open(OWNER, card.space()).await;
    peer.watch(1, &card, ["title"]).await;
    let first = peer.settled("title").await;
    assert_eq!(text(&first, "title"), "Ada");
    assert_eq!(first.height, 1);
    assert_eq!(Vec::from_iter(first.sources.keys()), [&profile.space()]);

    call(
        &mut owner,
        &format!("{}/rename", profile.instance),
        json!({}),
        31,
    )
    .await;
    let second = peer.settled("title").await;
    assert_eq!(text(&second, "title"), "Grace");
    let position = |image: &Image| image.sources[&profile.space()].position;
    assert!(position(&second) > position(&first));

    // A consumer that came through the profile's space may not go back.
    let mut cyclic = host.peer().await;
    cyclic
        .send(Request::Open(Open {
            space: card.space(),
            expected_epoch: 1,
            viewer_evidence: ViewerEvidence::ForwardedSession(Box::new(host.evidence(OWNER))),
            visited_path: vec![profile.space()],
        }))
        .await;
    cyclic.watch(1, &card, ["title"]).await;
    let cut = cyclic.image().await;
    assert!(
        !cut.fields
            .values()
            .any(|field| { field.value == Some(Value::text(&"Grace".into())) })
    );
    assert!(cut.sources.is_empty());

    host.gate.seal(profile.name());
    let mut late = host.open(OWNER, card.space()).await;
    late.watch(1, &card, ["title"]).await;
    let waiting = late.image().await;
    assert!(waiting.fields.is_empty());
    assert_eq!(
        waiting.pending,
        BTreeMap::from([("title".into(), Pending::Waiting)])
    );
    host.gate.open(profile.name(), 1);
    assert_eq!(text(&late.settled("title").await, "title"), "Grace");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_stays_within_its_budgets() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    // Six doublings fill the image limit without one costly event.
    let page = "a".repeat(MAX_IMAGE_BYTES >> 6);
    let large = PROFILE
        .replace("Ada", &page)
        .replace("\"Grace\"", "s.name+s.name");
    let large = host.install(&mut owner, 10, &large).await;
    for n in 30..36 {
        call(
            &mut owner,
            &format!("{}/rename", large.instance),
            json!({}),
            n,
        )
        .await;
    }

    let mut peer = host.open(OWNER, large.space()).await;
    peer.watch(1, &large, ["name"]).await;
    peer.ended(EndReason::OverBudget).await;

    let mut peer = host.open(OWNER, large.space()).await;
    for watch_id in 0..64 {
        peer.watch(watch_id, &large, ["absent"]).await;
        assert_eq!(peer.image().await.watch_id, watch_id);
    }
    peer.watch(64, &large, ["absent"]).await;
    peer.ended(EndReason::OverBudget).await;
    host.stop().await;
}

/// A stream that breaks the protocol closes without a message.
#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_stream_closes() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;

    let mut unopened = host.peer().await;
    unopened.send(Request::Renew { seq: 1 }).await;
    assert!(unopened.rest().await.is_empty());

    let mut twice = host.open(OWNER, profile.space()).await;
    twice.watch(1, &profile, ["name"]).await;
    twice.image().await;
    twice.watch(1, &profile, ["name"]).await;
    assert!(twice.rest().await.is_empty());

    // Arguments are never ignored. The watch that carries them is refused.
    let mut peer = host.open(OWNER, profile.space()).await;
    peer.send(Request::Watch(Watch {
        watch_id: 3,
        instance: profile.row(),
        export_names: names(["name"]),
        last_cut: None,
        arguments: Some(QueryArguments::new(vec![1])),
    }))
    .await;
    assert_eq!(peer.frame().await.unwrap(), refusal(Some(3)));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopping_server_closes_its_streams() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let mut peer = host.open(OWNER, profile.space()).await;
    peer.watch(1, &profile, ["name"]).await;
    peer.image().await;
    drop(owner);
    let peers = host.peers.clone();
    host.stop().await;
    peer.ended(EndReason::Closing).await;
    let (reader, writer) = tokio::io::split(tokio::io::duplex(1).0);
    assert!(peers.accept(reader, writer).await.is_err());
}

/// One watch reads the exports that one plan declares.
#[tokio::test(flavor = "multi_thread")]
async fn an_inherited_export_needs_its_own_watch() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let saved = host.save(&mut owner, &profile.base, 20, FRAMED).await;
    let framed = Installed {
        instance: host.instantiate_over(&profile, &saved).await,
        base: profile.base.clone(),
    };
    let mut peer = host.open(OWNER, framed.space()).await;

    peer.watch(1, &framed, ["heading", "name"]).await;
    let both = peer.image().await;
    assert_eq!(text(&both, "heading"), "Profile");
    assert_eq!(
        both.pending,
        BTreeMap::from([("name".into(), Pending::Separate)])
    );

    peer.watch(2, &framed, ["name"]).await;
    let inherited = peer.image().await;
    assert_eq!(text(&inherited, "name"), "Ada");
    assert_ne!(inherited.provider_plan_hash, both.provider_plan_hash);
    host.stop().await;
}

/// XSPACE-40. An image has one audience. An export with another label, because it
/// comes through a private input or because it does not, needs its own watch.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_through_a_private_input_does_not_label_the_others() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let private = FRAMED
        .replace("{pattern,", "{pattern, type Confidential,")
        .replace(
            "export const",
            r#"type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
export const"#,
        )
        .replace(
            "InstanceRef<{name: string}>}>",
            "Confidential<InstanceRef<{name: string}>, Owner>}>",
        );
    let saved = host.save(&mut owner, &profile.base, 20, &private).await;
    let framed = Installed {
        instance: host.instantiate_over(&profile, &saved).await,
        base: profile.base.clone(),
    };
    let mut peer = host.open(OWNER, framed.space()).await;

    peer.watch(1, &framed, ["absent", "heading", "name"]).await;
    let first = peer.image().await;
    assert_eq!(text(&first, "name"), "Ada");
    assert_eq!(
        first.pending,
        BTreeMap::from([
            ("absent".into(), Pending::Unavailable),
            ("heading".into(), Pending::Separate),
        ])
    );
    peer.watch(2, &framed, ["heading"]).await;
    let public = peer.image().await;
    assert_eq!(text(&public, "heading"), "Profile");
    let clauses = |image: &Image| image.audience_label.confidentiality.len();
    assert!(clauses(&first) > clauses(&public));

    // For someone who may not read the input, the wrapper has no such export.
    grant(&mut owner, &framed, READER, 30).await;
    let mut other = host.open(READER, framed.space()).await;
    other.watch(1, &framed, ["absent", "heading", "name"]).await;
    let theirs = other.image().await;
    assert_eq!(text(&theirs, "heading"), "Profile");
    assert_eq!(
        theirs.pending,
        BTreeMap::from([
            ("absent".into(), Pending::Unavailable),
            ("name".into(), Pending::Unavailable),
        ])
    );
    assert_eq!(clauses(&theirs), clauses(&public));
    host.stop().await;
}

/// XSPACE-50. A source that refuses the viewer is read again once it admits
/// them.
#[tokio::test(flavor = "multi_thread")]
async fn a_deeper_source_appears_once_it_admits_the_viewer() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let profile = host.install(&mut owner, 10, PROFILE).await;
    let card = host.install(&mut owner, 20, CARD).await;
    let args = json!({"profile": profile.instance.to_string()});
    call(&mut owner, &format!("{}/add", card.instance), args, 30).await;
    grant(&mut owner, &card, READER, 31).await;

    let mut peer = host.open(READER, card.space()).await;
    peer.watch(1, &card, ["title"]).await;
    let refused = peer.settled("title").await;
    assert!(!format!("{refused:?}").contains("Ada"), "{refused:?}");

    grant(&mut owner, &profile, READER, 32).await;
    assert_eq!(text(&peer.settled("title").await, "title"), "Ada");
    host.stop().await;
}

/// Another server shows a value of a role without people to nobody, and shows it
/// to who comes into the list later, with what was written before.
#[tokio::test(flavor = "multi_thread")]
async fn a_value_of_a_role_appears_once_the_list_has_the_viewer() {
    let host = Host::start().await;
    let mut owner = host.client(OWNER).await;
    let nobody = json!({"helpers": []});
    let (party, lock) = host.install_with(&mut owner, 10, PARTY, nobody).await;
    call(
        &mut owner,
        &format!("{}/write", party.instance),
        json!({}),
        20,
    )
    .await;
    grant(&mut owner, &party, READER, 21).await;

    let mut peer = host.open(READER, party.space()).await;
    peer.watch(1, &party, ["plan"]).await;
    let refused = peer.settled("plan").await;
    let shown = refused.fields.get("plan").and_then(|f| f.value.as_ref());
    assert_eq!(shown, None);

    let args = json!({
        "instance": hex::encode(party.row()),
        "input": lock["exports"]["active"]["input:entry#Party.helpers"],
        "binding": [did(&id(READER))],
    });
    call(&mut owner, &format!("{}/bind", party.base), args, 22).await;
    assert_eq!(text(&peer.settled("plan").await, "plan"), "a surprise");
    host.stop().await;
}
