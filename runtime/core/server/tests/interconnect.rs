//! The router interconnect, `cf-crrt/1`, against a real signed directory: a
//! router's QUIC connection and its streams, the gate, the space each
//! stream is confined to, and byte vectors that `cf-crab-wire` (the
//! router's implementation, in `common-cluster`) wrote, so the two
//! implementations agree on every byte.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::{
    Core,
    describe::{Describe, Described},
    resolve::{Resolve, Resolved, ResolvedMessage},
    session::{ClientKind, Closing, Control, CoreSupport, Open, Refused},
    space::arguments,
};
use commonfabric_core_exec::{
    Datum, Value as ExecValue,
    client::Event as RowEvent,
    space_instance::{
        self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, Subject, requests::RequestVerb,
        space_review_signing_bytes,
    },
};
use commonfabric_core_identity::{
    Covered, Delegation, DelegationId, Kind, MlDsa65Did, ReadDelegation, ReadsFor, Role as Ceiling,
    Scope, SigningKey, Target as Revoked,
};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{ExecutablePlan, executable_hash},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, did},
    directory::{CreationPolicy, Directory, sharded_path},
    http::serve_directory,
    interconnect::{
        self, GateRefusal, GateTable, HostMsg, Interconnect, InterconnectGate, MAX_FRAME_BYTES,
        MAX_HOST_FRAME, SessionBinding, SessionDelegation, SpaceControl, StreamOpenHeader,
        WireError, WriteGuard, WritePermit,
    },
    lifecycle::{
        Features, SessionConfig, Sessions,
        chain::{Policy, Revocations, verify_routed_open},
        open_bytes,
    },
    protocol::*,
};
use commonfabric_core_store::{
    binding::{self, Store},
    events::{Admission, EventAdmission, EventTarget, reserved_bound},
    labels::LabelStore,
    log::EventOutcome,
    outbox::{Binding, Outbox, OutboxResponse},
    schema::{RelationKey, Value as StoreValue},
    sequencer::{BatchOptions, EventOverlay, OverlayView, Sequencer},
};
use futures_util::{SinkExt, StreamExt, future::BoxFuture, poll};
use rustls::crypto::aws_lc_rs::{cipher_suite, kx_group};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::tungstenite::Message;

type Identity = (
    Vec<rustls::pki_types::CertificateDer<'static>>,
    rustls::pki_types::PrivateKeyDer<'static>,
);

fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

fn id(n: u8) -> [u8; 32] {
    key(n).did().digest()
}

fn space(n: u8) -> MlDsa65Did {
    MlDsa65Did::from_digest(id(n))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// A certificate authority.
struct Ca {
    cert: rustls::pki_types::CertificateDer<'static>,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}

impl Ca {
    fn new(name: &str) -> Self {
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
        let cert = params.self_signed(&key).unwrap().der().clone();
        Self {
            cert,
            issuer: rcgen::Issuer::new(params, key),
        }
    }

    fn roots(&self) -> rustls::RootCertStore {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.cert.clone()).unwrap();
        roots
    }

    fn issue(&self, name: &str, usage: rcgen::ExtendedKeyUsagePurpose) -> Identity {
        let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        params.extended_key_usages = vec![usage];
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        (vec![cert.der().clone()], key.into())
    }

    fn issue_p256(&self, name: &str, usage: rcgen::ExtendedKeyUsagePurpose) -> Identity {
        let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        params.extended_key_usages = vec![usage];
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        (vec![cert.der().clone()], key.into())
    }

    fn router(&self) -> Identity {
        self.issue("router.test", rcgen::ExtendedKeyUsagePurpose::ClientAuth)
    }
}

struct FailingGuard {
    inner: Option<WritePermit>,
    refusal: GateRefusal,
}

impl WriteGuard for FailingGuard {
    fn finish(mut self: Box<Self>) -> Result<(), GateRefusal> {
        drop(self.inner.take());
        Err(self.refusal)
    }
}

/// The gate a test sets, which counts what it admits and can seal a space
/// at a chosen point of a stream's opening.
#[derive(Default)]
struct Gate {
    table: GateTable,
    /// How many requests the gate has admitted.
    admitted: watch::Sender<usize>,
    /// Seals the space once this many more checks have passed. Zero is never.
    seal_after: AtomicUsize,
    /// While set, streams that open subscribe to no change of the gate, so
    /// only their requests' admissions see it.
    muted: AtomicBool,
    silent: watch::Sender<()>,
    /// When set, every newly admitted permit's [`WriteGuard::finish`] returns
    /// this refusal.
    fail_finish: std::sync::Mutex<Option<GateRefusal>>,
    /// Spaces reported as hosted on another node in the cluster.
    remote: std::sync::Mutex<BTreeSet<String>>,
}

impl std::ops::Deref for Gate {
    type Target = GateTable;
    fn deref(&self) -> &GateTable {
        &self.table
    }
}

impl Gate {
    fn admit(
        &self,
        admission: Result<WritePermit, GateRefusal>,
    ) -> Result<WritePermit, GateRefusal> {
        let refusal = *self.fail_finish.lock().unwrap();
        admission.map(|permit| {
            self.admitted.send_modify(|n| *n += 1);
            match refusal {
                Some(refusal) => WritePermit::with_guard(FailingGuard {
                    inner: Some(permit),
                    refusal,
                }),
                None => permit,
            }
        })
    }
}

impl InterconnectGate for Gate {
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
        self.table.check(space, epoch)?;
        let armed = self
            .seal_after
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        if armed == Ok(1) {
            self.table.seal(space);
        }
        Ok(())
    }

    fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
        self.admit(self.table.admit_write(space, epoch))
    }

    fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
        self.admit(self.table.admit_local(space))
    }

    fn changes(&self, space: &str) -> watch::Receiver<()> {
        if self.muted.load(Ordering::SeqCst) {
            return self.silent.subscribe();
        }
        self.table.changes(space)
    }

    fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()> {
        self.table.drained(space)
    }

    fn known_remote(&self, space: &str) -> bool {
        self.remote.lock().unwrap().contains(space)
    }
}

/// A signed directory serving the interconnect, whose gate the test sets.
struct Host {
    addr: SocketAddr,
    /// Where the session socket and the HTTP routes listen.
    http: SocketAddr,
    gate: Arc<Gate>,
    spaces: SpaceControl,
    sessions: Sessions,
    /// Issues host certificates; routers trust it.
    hosts: Ca,
    /// Issues router certificates; the host trusts it.
    routers: Ca,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    dir: tempfile::TempDir,
}

impl Host {
    async fn start() -> Self {
        Self::serve(tempfile::tempdir().unwrap()).await
    }

    /// Serves the directory under `dir`, which another host may have left.
    async fn serve(dir: tempfile::TempDir) -> Self {
        Self::serve_with(dir, false, 4).await
    }

    async fn serve_with(
        dir: tempfile::TempDir,
        require_session_binding: bool,
        creator_limit: usize,
    ) -> Self {
        Self::serve_with_authority(dir, require_session_binding, creator_limit, None).await
    }

    async fn serve_with_authority(
        dir: tempfile::TempDir,
        require_session_binding: bool,
        creator_limit: usize,
        authority: Option<String>,
    ) -> Self {
        Self::serve_with_creators(dir, require_session_binding, creator_limit, authority, &[1])
            .await
    }

    async fn serve_with_creators(
        dir: tempfile::TempDir,
        require_session_binding: bool,
        creator_limit: usize,
        authority: Option<String>,
        creators: &[u8],
    ) -> Self {
        let config = SessionConfig {
            authority,
            ..Default::default()
        };
        Self::serve_with_config(
            dir,
            require_session_binding,
            creator_limit,
            config,
            creators,
        )
        .await
    }

    async fn serve_with_config(
        dir: tempfile::TempDir,
        require_session_binding: bool,
        creator_limit: usize,
        sessions: SessionConfig,
        creators: &[u8],
    ) -> Self {
        let public = dir.path().join("public");
        fs::create_dir_all(&public).unwrap();
        let (hosts, routers) = (Ca::new("hosts"), Ca::new("routers"));
        let (chain, cert_key) =
            hosts.issue("host.test", rcgen::ExtendedKeyUsagePurpose::ServerAuth);
        let config = interconnect::server_config(
            chain,
            cert_key,
            routers.roots(),
            interconnect::transport(1 << 20, 8 << 20, 64),
        )
        .unwrap();
        let gate = Arc::new(Gate::default());
        let endpoint = Interconnect::bind(
            SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            config,
            gate.clone(),
        )
        .unwrap()
        .require_session_binding(require_session_binding);
        let addr = endpoint.local_addr().unwrap();
        let spaces = endpoint.spaces();
        let auth = Auth::new(key(99), sessions)
            .unwrap()
            .with_interconnect(endpoint);
        let sessions = auth.sessions();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let policy = CreationPolicy {
            creators: creators
                .iter()
                .map(|&seed| (did(&id(seed)), creator_limit))
                .collect(),
            max_file_bytes: 16,
            max_pending_file_bytes: 64,
            upload_lifetime_ms: 60_000,
            ..Default::default()
        };
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("directory"),
            policy,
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
            http,
            gate,
            spaces,
            sessions,
            hosts,
            routers,
            stop,
            task,
            dir,
        }
    }

    /// The file holding space `n`'s rows.
    fn database(&self, n: u8) -> PathBuf {
        self.own_files(n)[1].join("space.sqlite")
    }

    /// Space `n`'s own files: its record, its data directory and its
    /// restore journal.
    fn own_files(&self, n: u8) -> [PathBuf; 3] {
        let root = self.dir.path().join("directory");
        ["records", "data", "restore"].map(|tree| sharded_path(&root.join(tree), id(n)))
    }

    /// Resolves once the server answers HTTP, which it does only after its
    /// directory has opened.
    async fn serving(&self) {
        let mut stream = TcpStream::connect(self.http).await.unwrap();
        let request = format!(
            "GET /health HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.http
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut reply = vec![];
        let read = stream.read_to_end(&mut reply);
        timeout(socket::LIMIT, read).await.unwrap().unwrap();
        assert!(reply.starts_with(b"HTTP/1.1 200"), "{reply:?}");
    }

    async fn stop(self) {
        self.leave().await;
    }

    /// Stops the host and returns what it served.
    async fn leave(self) -> tempfile::TempDir {
        drop(self.sessions);
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self.dir
    }

    /// A router's client configuration: TLS 1.3, `cf-crrt/1`, AES-256-GCM
    /// then AES-128-GCM, key exchange limited to `kx`, presenting
    /// `identity` if any.
    fn client(
        &self,
        kx: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
        identity: Option<Identity>,
    ) -> quinn::ClientConfig {
        self.client_with(vec![AES_256, AES_128], kx, identity, Arc::default())
    }

    /// A router's client configuration offering `suites` in that order,
    /// logging its traffic secrets' sizes to `secrets`. (rustls makes no
    /// QUIC connection without `TLS13_AES_128_GCM_SHA256` among them, for
    /// Initial packets: RFC 9001, section 5.2.)
    fn client_with(
        &self,
        suites: Vec<rustls::SupportedCipherSuite>,
        kx: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
        identity: Option<Identity>,
        secrets: Arc<SecretSizes>,
    ) -> quinn::ClientConfig {
        let provider = rustls::crypto::CryptoProvider {
            cipher_suites: suites,
            kx_groups: kx,
            ..rustls::crypto::aws_lc_rs::default_provider()
        };
        let builder = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(self.hosts.roots());
        let mut tls = match identity {
            Some((chain, key)) => builder.with_client_auth_cert(chain, key).unwrap(),
            None => builder.with_no_client_auth(),
        };
        tls.alpn_protocols = vec![interconnect::ALPN.to_vec()];
        tls.key_log = secrets;
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
        quinn::ClientConfig::new(Arc::new(crypto))
    }

    async fn connect(
        &self,
        config: quinn::ClientConfig,
    ) -> (
        quinn::Endpoint,
        Result<quinn::Connection, quinn::ConnectionError>,
    ) {
        let endpoint = quinn::Endpoint::client(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let connection = endpoint
            .connect_with(config, self.addr, "host.test")
            .unwrap()
            .await;
        (endpoint, connection)
    }

    /// A router: a trusted certificate and the hybrid key exchange.
    async fn router(&self) -> (quinn::Endpoint, quinn::Connection) {
        let config = self.client(
            vec![kx_group::SECP384R1MLKEM1024],
            Some(self.routers.router()),
        );
        let (endpoint, connection) = self.connect(config).await;
        (endpoint, connection.unwrap())
    }
}

/// One routed session: a stream on a router's connection.
struct Route {
    send: quinn::SendStream,
    recv: quinn::RecvStream,
}

impl Route {
    async fn open(
        connection: &quinn::Connection,
        principal: u8,
        space_seed: u8,
        epoch: u64,
    ) -> Self {
        Self::bound(connection, principal, space_seed, epoch, None).await
    }

    /// A routed session the router welcomed signed, bound by `binding`.
    async fn bound(
        connection: &quinn::Connection,
        principal: u8,
        space_seed: u8,
        epoch: u64,
        binding: Option<SessionBinding>,
    ) -> Self {
        let header = StreamOpenHeader {
            session_id: [principal; 16],
            principal: PrincipalId(id(principal)),
            space: space(space_seed),
            target_epoch: epoch,
            binding,
            extensions: Default::default(),
        };
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        Self { send, recv }
    }

    async fn send(&mut self, message: Vec<u8>) {
        interconnect::write_frame(&mut self.send, &message)
            .await
            .unwrap();
    }

    /// The next host frame, or `None` once the host finished the stream.
    async fn next(&mut self) -> Option<HostMsg> {
        let frame = interconnect::read_frame(&mut self.recv, MAX_HOST_FRAME)
            .await
            .unwrap()?;
        Some(HostMsg::decode(&frame).unwrap())
    }

    /// Finishes the stream, and waits until the host has finished it too.
    async fn end(mut self) {
        self.send.finish().unwrap();
        timeout(socket::LIMIT, async {
            while self.next().await.is_some() {}
        })
        .await
        .unwrap();
    }

    async fn crab(&mut self) -> Vec<u8> {
        match self.next().await {
            Some(HostMsg::Crab(message)) => message,
            other => panic!("Expected a CRAB message, got {other:?}"),
        }
    }

    /// The stream's refusal, after which the host sends nothing more.
    async fn refused(&mut self) -> GateRefusal {
        let refusal = match self.next().await {
            Some(HostMsg::Refused(refusal)) => refusal,
            other => panic!("Expected a refusal, got {other:?}"),
        };
        assert_eq!(self.next().await, None);
        refusal
    }

    /// The stream's refusal, after any messages the host sent before it.
    async fn refused_after_messages(&mut self) -> GateRefusal {
        loop {
            match self.next().await {
                Some(HostMsg::Crab(_)) => (),
                Some(HostMsg::Refused(refusal)) => {
                    assert_eq!(self.next().await, None);
                    return refusal;
                }
                None => panic!("The stream ended without a refusal"),
            }
        }
    }
}

/// A session that answers each request in turn.
trait Session {
    async fn exchange(&mut self, message: Vec<u8>) -> Vec<u8>;
}

impl Session for Route {
    async fn exchange(&mut self, message: Vec<u8>) -> Vec<u8> {
        self.send(message).await;
        self.crab().await
    }
}

impl Session for socket::Socket {
    async fn exchange(&mut self, message: Vec<u8>) -> Vec<u8> {
        self.send(Message::Binary(message.into())).await.unwrap();
        self.next().await.unwrap().unwrap().into_data().to_vec()
    }
}

fn create(n: u8) -> Vec<u8> {
    let mut genesis = Genesis {
        space_id: id(n),
        first_owner: id(1),
        created_at_ms: 7,
        root: None,
        signature: vec![],
        space_key: vec![],
    };
    genesis.sign(&key(n)).unwrap();
    Create {
        request_id: 1,
        genesis,
    }
    .encode()
    .unwrap()
}

/// Creates space `n` on `route`, returning its instance.
async fn created(route: &mut impl Session, n: u8) -> [u8; 32] {
    let reply = route.exchange(create(n)).await;
    let Ok(Created {
        result: CreateResult::Created { space_instance, .. },
        ..
    }) = Created::decode(&reply).ok_or(())
    else {
        panic!("Create refused")
    };
    space_instance
}

type Target = ([u8; 32], [u8; 32]);

fn subscription((space, instance): Target, view: u32) -> Vec<u8> {
    ClientMessage::Subscribe(SubscribeMessage {
        sub_id: view,
        request_id: 9,
        space: space.to_vec(),
        instance: instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 20,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    })
    .encode()
    .unwrap()
}

/// A granted reader, as a signed space verb.
fn grant(n: u8) -> SpaceVerb<'static> {
    SpaceVerb::Grant(Subject::Principal(PrincipalId(id(n))), Role::Reader)
}

/// An event for `verb`, signed by principal 1 over the nonce the host
/// issued for it.
async fn signed(
    route: &mut impl Session,
    target: Target,
    n: u8,
    verb: SpaceVerb<'_>,
) -> EventMessage {
    let review = Review {
        space_id: target.0,
        request_id: 5,
        verb_id: verb.id() as u32,
    };
    let nonce = Nonce::decode(&route.exchange(review.encode().unwrap()).await)
        .unwrap()
        .nonce;
    let evidence = space_review_signing_bytes(&core::Review {
        space_id: target.0,
        verb_id: verb.id(),
        args_digest: content_hash(&verb.arguments()),
        nonce,
        gesture_time_ms: now() as i64,
        surface: ReviewSurface::Terminal,
    });
    let signature = key(1).try_sign_cose(&evidence).unwrap();
    let evidence = commonfabric_core_identity::cose::SignedRecord {
        statement: &evidence,
        signature: &signature,
        key: key(1).public_key(),
    }
    .encode();
    event(target, n, verb, Some(evidence))
}

fn event(
    (space, instance): Target,
    n: u8,
    verb: SpaceVerb<'_>,
    evidence: Option<Vec<u8>>,
) -> EventMessage {
    EventMessage {
        space: space.to_vec(),
        instance: instance.to_vec(),
        handler: verb.id() as u32,
        client_event_id: vec![n; 32],
        plan: None,
        created_at_ms: now() as f64,
        arguments: verb.arguments(),
        evidence,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    }
}

async fn invoke(route: &mut impl Session, event: &EventMessage) -> FrameMessage {
    let reply = route
        .exchange(ClientMessage::Event(event.clone()).encode().unwrap())
        .await;
    let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(frame.outcomes[0].client_event_id, event.client_event_id);
    frame
}

async fn commit(
    route: &mut impl Session,
    target: Target,
    n: u8,
    verb: SpaceVerb<'_>,
) -> EventMessage {
    let event = signed(route, target, n, verb).await;
    let frame = invoke(route, &event).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    event
}

/// What the host recorded for `event`.
async fn settled(route: &mut impl Session, target: Target, event: &EventMessage) -> SettledState {
    let query = OutcomeQuery {
        request_id: 7,
        space_id: target.0,
        target: event.outcome_target().unwrap(),
        client_event_id: event.client_event_id.clone().try_into().unwrap(),
    };
    Settled::decode(&route.exchange(query.encode().unwrap()).await)
        .unwrap()
        .state
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// `cf-crab-wire`'s encodings of a header for session `11..`, principal
/// `22..`, epoch `0x0102030405060708` and the space whose digest is `33..`,
/// and of each kind of host frame.
const HEADER_VECTOR: &str = "4352525401111111111111111111111111111111112222222222222222222222222222222222222222222222222222222222222222080706050403020139646964\
3a706565723a337a516d526e576e51566b32774364426947423448534d4c56703574786161727a7461576138314b665967734a67583400";
fn host_vectors() -> [(&'static str, HostMsg); 4] {
    [
        ("004352414201", HostMsg::Crab(b"CRAB\x01".to_vec())),
        (
            "010700000000000000",
            HostMsg::Refused(GateRefusal::StaleEpoch { current: 7 }),
        ),
        (
            "0200",
            HostMsg::Refused(GateRefusal::GateClosed { current: None }),
        ),
        (
            "02010900000000000000",
            HostMsg::Refused(GateRefusal::GateClosed { current: Some(9) }),
        ),
    ]
}

#[test]
fn headers_and_host_frames_match_the_routers_bytes() {
    let header = StreamOpenHeader {
        session_id: [0x11; 16],
        principal: PrincipalId([0x22; 32]),
        space: MlDsa65Did::from_digest([0x33; 32]),
        target_epoch: 0x0102_0304_0506_0708,
        binding: None,
        extensions: Default::default(),
    };
    let bytes = hex(HEADER_VECTOR);
    assert_eq!(header.encode(), bytes);
    assert_eq!(StreamOpenHeader::decode(&bytes), Ok((header, bytes.len())));
    for (vector, message) in host_vectors() {
        assert_eq!(message.encode(), hex(vector));
        assert_eq!(HostMsg::decode(&hex(vector)), Ok(message));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_routed_session_subscribes_commits_and_reads_its_outcome() {
    let host = Host::start().await;
    host.gate.open(space(10).as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);

    let first = route.exchange(subscription(target, 3)).await;
    let ServerMessage::First(first) = ServerMessage::decode(&first).unwrap() else {
        panic!("Subscription refused")
    };
    assert_eq!(first.sub_id, 3);
    assert_eq!(&first.dictionaries.identifiers[4..36], &target.1);

    let event = signed(&mut route, target, 1, grant(3)).await;
    let frame = invoke(&mut route, &event).await;
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(frame.deltas[0].sub_id, 3);
    assert!(matches!(
        settled(&mut route, target, &event).await,
        SettledState::Found(call::Outcome {
            disposition: Disposition::Committed { .. },
            ..
        })
    ));
    // The stream is the session: it holds one lease, released with it.
    assert_eq!(host.sessions.active(), 1);
    route.send.finish().unwrap();
    assert_eq!(route.next().await, None);
    host.stop().await;
}

/// The binding a router gives principal `n`'s signed session.
fn binding(n: u8, anchor: [u8; 32]) -> SessionBinding {
    SessionBinding {
        slot: 0,
        anchor,
        render_validity_ms: 60_000,
        public_key: Box::new(*key(n).public_key()),
    }
}

/// A signed invocation (kind 41) of `verb` on `target` by principal `n`,
/// signed under `anchor`, as labs' client signs one.
fn signed_invocation(n: u8, anchor: [u8; 32], target: Target, verb: &SpaceVerb<'_>) -> Vec<u8> {
    use commonfabric_core_protocol::interaction::{
        Action, Authority, Body, Event, Invocation, Signed, Target as Invoked,
    };
    let mut signed = Signed {
        request_id: 1,
        session_slot: 0,
        space: key(10).public_key().to_vec(),
        body: Body::Invoke(Invocation {
            branch: None,
            client_event_id: vec![0x41; 16],
            event_seq: 1,
            created_at_ms: now(),
            action: Action::Event(Box::new(Event {
                target: Invoked {
                    instance: target.1,
                    handler: verb.id() as u32,
                    owning_row: None,
                },
                plan_hash: [0; 32],
                after_burst_id: None,
                sealed_burst: None,
                arguments: verb.arguments(),
                dependencies: vec![],
                session_scope_values: vec![],
                authority: Authority::Ordinary,
                statement: vec![],
            })),
        }),
        signature: vec![],
    };
    let payload = signed
        .payload(anchor, None, commonfabric_core_identity::sha256)
        .unwrap();
    signed.signature = key(n).try_sign_cose(&payload).unwrap().to_vec();
    signed.encode().unwrap()
}

/// A routed session whose router welcomed it signed (`d52-compact`) is
/// bound as the router bound it: what the client signs under that
/// binding is verified and answered, under any other anchor it ends the
/// session, as does a signed invocation in an unsigned session and an
/// unsigned event in a signed one, as on a session the host welcomed
/// itself. A binding whose key is not the principal's is not a header.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_signed_routed_session_verifies_what_its_client_signs() {
    let host = Host::start().await;
    host.gate.open(space(10).as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut setup = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut setup, 10).await);
    let anchor = [0x5a; 32];

    // Signed under the binding: verified, and answered with a CRAB message
    // naming the invocation, whatever the directory makes of it.
    let mut route = Route::bound(&connection, 1, 10, 1, Some(binding(1, anchor))).await;
    route
        .send(signed_invocation(1, anchor, target, &grant(3)))
        .await;
    let reply = route.crab().await;
    let answered = match reply[5] {
        43 => {
            commonfabric_core_protocol::interaction::Failure::decode(&reply)
                .unwrap()
                .client_event_id
        }
        _ => FrameMessage::decode_batch(&reply).unwrap().0.outcomes[0]
            .client_event_id
            .clone(),
    };
    assert_eq!(answered, vec![0x41; 16]);
    // An unsigned event in the signed session ends it.
    let event = signed(&mut route, target, 2, grant(4)).await;
    route
        .send(ClientMessage::Event(event).encode().unwrap())
        .await;
    assert_eq!(route.next().await, None);

    // Signed under another anchor, or with no binding at all: the session
    // ends, and nothing is answered.
    let mut other = Route::bound(&connection, 1, 10, 1, Some(binding(1, [0x5b; 32]))).await;
    other
        .send(signed_invocation(1, anchor, target, &grant(3)))
        .await;
    assert_eq!(other.next().await, None);
    let mut unsigned = Route::open(&connection, 1, 10, 1).await;
    unsigned
        .send(signed_invocation(1, anchor, target, &grant(3)))
        .await;
    assert_eq!(unsigned.next().await, None);

    // A binding naming principal 2's key on principal 1's header.
    let mut bytes = StreamOpenHeader {
        session_id: [1; 16],
        principal: PrincipalId(id(1)),
        space: space(10),
        target_epoch: 1,
        binding: Some(binding(2, anchor)),
        extensions: Default::default(),
    }
    .encode();
    assert_eq!(StreamOpenHeader::decode(&bytes), Err(WireError::Extension));
    // With the right key, it round-trips, with an extension this host does
    // not know.
    let header = StreamOpenHeader {
        session_id: [1; 16],
        principal: PrincipalId(id(1)),
        space: space(10),
        target_epoch: 1,
        binding: Some(binding(1, anchor)),
        extensions: [(7, b"later".to_vec())].into(),
    };
    bytes = header.encode();
    assert_eq!(StreamOpenHeader::decode(&bytes), Ok((header, bytes.len())));
    host.stop().await;
}

/// The handshake fails with TLS alert `alert` and no session opens.
async fn refused_handshake(host: &Host, config: quinn::ClientConfig, alert: u8) {
    let (_endpoint, connection) = host.connect(config).await;
    // In TLS 1.3 a client can finish before the server has checked its
    // certificate; it then sees the server close the connection.
    let error = match connection {
        Err(error) => error,
        Ok(connection) => connection.closed().await,
    };
    let code = match &error {
        quinn::ConnectionError::TransportError(e) => e.code,
        quinn::ConnectionError::ConnectionClosed(c) => c.error_code,
        other => panic!("Unexpected connection error: {other}"),
    };
    assert_eq!(code, quinn::TransportErrorCode::crypto(alert), "{error}");
    assert_eq!(host.sessions.active(), 0);
}

/// The sizes of the application traffic secrets a client derived: 48
/// bytes under a SHA-384 suite (`TLS13_AES_256_GCM_SHA384`), 32 under a
/// SHA-256 one. It shows which suite was negotiated.
#[derive(Debug, Default)]
struct SecretSizes(std::sync::Mutex<Vec<usize>>);

impl rustls::KeyLog for SecretSizes {
    fn log(&self, label: &str, _client_random: &[u8], secret: &[u8]) {
        if label == "CLIENT_TRAFFIC_SECRET_0" {
            self.0.lock().unwrap().push(secret.len());
        }
    }

    fn will_log(&self, _label: &str) -> bool {
        true
    }
}

const AES_256: rustls::SupportedCipherSuite = cipher_suite::TLS13_AES_256_GCM_SHA384;
const AES_128: rustls::SupportedCipherSuite = cipher_suite::TLS13_AES_128_GCM_SHA256;

const HANDSHAKE_FAILURE: u8 = 40;
const ACCESS_DENIED: u8 = 49;
const UNKNOWN_CA: u8 = 48;
const CERTIFICATE_REQUIRED: u8 = 116;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_router_certificate_and_cnsa_level_5_connect() {
    let host = Host::start().await;
    host.gate.open(space(10).as_str(), 1);
    let hybrid = || vec![kx_group::SECP384R1MLKEM1024];
    refused_handshake(&host, host.client(hybrid(), None), CERTIFICATE_REQUIRED).await;
    let intruder = Some(Ca::new("intruders").router());
    refused_handshake(&host, host.client(hybrid(), intruder), UNKNOWN_CA).await;
    // A host's certificate is not a router's, whatever its usage.
    let impostor = Some(
        host.hosts
            .issue("host.test", rcgen::ExtendedKeyUsagePurpose::ClientAuth),
    );
    refused_handshake(&host, host.client(hybrid(), impostor), UNKNOWN_CA).await;
    // Key exchange: classical curves, and ML-KEM-768 hybrids, are refused.
    for weak in [
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
        kx_group::X25519MLKEM768,
        kx_group::SECP256R1MLKEM768,
        kx_group::MLKEM768,
    ] {
        let client = host.client(vec![weak], Some(host.routers.router()));
        refused_handshake(&host, client, HANDSHAKE_FAILURE).await;
    }
    // A router that does not offer AES-256-GCM is refused: one offering
    // only AES-128-GCM, or ChaCha20-Poly1305.
    for weak in [
        vec![AES_128],
        vec![cipher_suite::TLS13_CHACHA20_POLY1305_SHA256, AES_128],
    ] {
        let client = host.client_with(weak, hybrid(), Some(host.routers.router()), Arc::default());
        refused_handshake(&host, client, ACCESS_DENIED).await;
    }
    // A trusted router with either ML-KEM-1024 group is served with
    // AES-256-GCM, even one that prefers AES-128-GCM.
    for (suites, kx) in [
        (vec![AES_256, AES_128], kx_group::SECP384R1MLKEM1024),
        (vec![AES_128, AES_256], kx_group::MLKEM1024),
    ] {
        let secrets = Arc::new(SecretSizes::default());
        let client = host.client_with(
            suites,
            vec![kx],
            Some(host.routers.router()),
            secrets.clone(),
        );
        let (_endpoint, connection) = host.connect(client).await;
        let mut route = Route::open(&connection.unwrap(), 1, 10, 1).await;
        created(&mut route, 10).await;
        assert_eq!(*secrets.0.lock().unwrap(), [48], "SHA-384: AES-256-GCM");
    }
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_acts_only_on_the_space_its_header_names() {
    let host = Host::start().await;
    for n in [10, 11] {
        host.gate.open(space(n).as_str(), 1);
    }
    let (_endpoint, connection) = host.router().await;
    let mut other = Route::open(&connection, 1, 11, 1).await;
    let elsewhere = (id(11), created(&mut other, 11).await);
    let mut route = Route::open(&connection, 1, 10, 1).await;
    // Neither creating, subscribing to nor writing to another space.
    let Some(Created {
        result: CreateResult::Refused,
        ..
    }) = Created::decode(&route.exchange(create(12)).await)
    else {
        panic!("Creating another space was not refused")
    };
    let refusal = route.exchange(subscription(elsewhere, 2)).await;
    assert!(matches!(
        ServerMessage::decode(&refusal),
        Ok(ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::Refused,
            ..
        }))
    ));
    let write = signed(&mut other, elsewhere, 4, grant(3)).await;
    let frame = invoke(&mut route, &write).await;
    assert!(
        matches!(&frame.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound),
        "{frame:?}"
    );
    // The stream still serves its own space, and the other space holds no
    // trace of the refused write.
    let target = (id(10), created(&mut route, 10).await);
    commit(&mut route, target, 5, grant(3)).await;
    assert!(matches!(
        settled(&mut other, elsewhere, &write).await,
        SettledState::NotRecorded { .. }
    ));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gate_refuses_new_streams_and_ends_open_ones_before_their_next_write() {
    let host = Host::start().await;
    let space = space(10);
    let (_endpoint, connection) = host.router().await;
    // No view of the space at all.
    let mut route = Route::open(&connection, 1, 10, 1).await;
    assert_eq!(
        route.refused().await,
        GateRefusal::GateClosed { current: None }
    );
    host.gate.open(space.as_str(), 1);
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    commit(&mut route, target, 1, grant(3)).await;
    let pending = signed(&mut route, target, 2, grant(4)).await;

    // The epoch advances: the open stream ends without another request,
    // and its next write is never read.
    host.gate.open(space.as_str(), 2);
    assert_eq!(
        route.refused().await,
        GateRefusal::StaleEpoch { current: 2 }
    );
    let late = ClientMessage::Event(pending.clone()).encode().unwrap();
    let _ = interconnect::write_frame(&mut route.send, &late).await;
    let mut stale = Route::open(&connection, 1, 10, 1).await;
    assert_eq!(
        stale.refused().await,
        GateRefusal::StaleEpoch { current: 2 }
    );
    // A stream from the future finds the gate closed at the host's epoch.
    let mut early = Route::open(&connection, 1, 10, 3).await;
    assert_eq!(
        early.refused().await,
        GateRefusal::GateClosed { current: Some(2) }
    );

    let mut current = Route::open(&connection, 1, 10, 2).await;
    assert!(matches!(
        settled(&mut current, target, &pending).await,
        SettledState::NotRecorded { .. }
    ));
    let sealed = signed(&mut current, target, 3, grant(5)).await;
    host.gate.seal(space.as_str());
    assert_eq!(
        current.refused().await,
        GateRefusal::GateClosed { current: Some(2) }
    );
    let mut closed = Route::open(&connection, 1, 10, 2).await;
    assert_eq!(
        closed.refused().await,
        GateRefusal::GateClosed { current: Some(2) }
    );

    host.gate.open(space.as_str(), 3);
    let mut reopened = Route::open(&connection, 1, 10, 3).await;
    for write in [&pending, &sealed] {
        assert!(matches!(
            settled(&mut reopened, target, write).await,
            SettledState::NotRecorded { .. }
        ));
    }
    // Control: the same query finds a write that did commit.
    let committed = commit(&mut reopened, target, 6, grant(6)).await;
    assert!(matches!(
        settled(&mut reopened, target, &committed).await,
        SettledState::Found(_)
    ));
    host.gate.forget(space.as_str());
    assert_eq!(
        reopened.refused().await,
        GateRefusal::GateClosed { current: None }
    );
    host.stop().await;
}

/// A read-only connection whose `data_version` moves with every commit that
/// another connection makes to the same file.
struct Commits(rusqlite::Connection);

impl Commits {
    fn to(path: &Path) -> Self {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        Self(rusqlite::Connection::open_with_flags(path, flags).unwrap())
    }

    fn version(&self) -> i64 {
        self.0
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .unwrap()
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sealed_space_drains_once_its_admitted_writes_have_committed() {
    let host = Host::start().await;
    let space = space(10);
    host.gate.open(space.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut setup = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut setup, 10).await);
    commit(&mut setup, target, 1, grant(3)).await;
    let mut writes = vec![];
    for n in 2..6 {
        writes.push(signed(&mut setup, target, n, grant(n + 10)).await);
    }
    let refused = writes.pop().unwrap();
    timeout(socket::LIMIT, host.gate.drained(space.as_str()))
        .await
        .unwrap();
    assert_eq!(host.gate.in_flight(space.as_str()), 0);

    // Another connection holds the database's write lock, so the admitted
    // writes wait inside the space's task.
    let lock = rusqlite::Connection::open(host.database(10)).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    let before = *host.gate.admitted.borrow();
    let mut routes = vec![];
    for write in &writes {
        let mut route = Route::open(&connection, 1, 10, 1).await;
        let event = ClientMessage::Event(write.clone()).encode().unwrap();
        route.send(event).await;
        routes.push(route);
    }
    let mut admitted = host.gate.admitted.subscribe();
    let all = admitted.wait_for(|n| *n == before + writes.len());
    timeout(socket::LIMIT, all).await.unwrap().unwrap();

    host.gate.seal(space.as_str());
    let mut drained = host.gate.drained(space.as_str());
    assert!(poll!(&mut drained).is_pending());
    assert_eq!(host.gate.in_flight(space.as_str()), writes.len());
    let mut late = Route::open(&connection, 1, 10, 1).await;
    let closed = GateRefusal::GateClosed { current: Some(1) };
    assert_eq!(late.refused().await, closed);
    assert!(poll!(&mut drained).is_pending());

    lock.execute_batch("ROLLBACK").unwrap();
    drop(lock);
    timeout(socket::LIMIT, drained).await.unwrap();
    let commits = Commits::to(&host.database(10));
    let version = commits.version();
    // The final cut, taken while the host still runs.
    let moved = tempfile::tempdir().unwrap();
    copy(
        &host.dir.path().join("directory"),
        &moved.path().join("directory"),
    );

    // Each stream ends refused, whether or not its outcome reached it, and
    // nothing a client sends afterwards commits.
    for (route, write) in routes.iter_mut().zip(&writes) {
        let event = ClientMessage::Event(write.clone()).encode().unwrap();
        let _ = interconnect::write_frame(&mut route.send, &event).await;
        let refusal = loop {
            match route.next().await {
                Some(HostMsg::Crab(_)) => (),
                Some(HostMsg::Refused(refusal)) => break refusal,
                None => panic!("The stream ended without a refusal"),
            }
        };
        assert_eq!(refusal, closed);
    }
    let (mut local, _) =
        socket::open_kind(format!("ws://{}/ws", host.http), 1, ClientKind::Row).await;
    let frame = invoke(&mut local, &refused).await;
    assert!(matches!(frame.outcomes[0].kind, Outcome::Busy { .. }));
    assert_eq!(commits.version(), version);
    drop(local);

    // The next host serves the cut, and recognizes a router's retry of every
    // write the first host admitted.
    let next = Host::serve(moved).await;
    next.gate.open(space.as_str(), 2);
    let (_endpoint, connection) = next.router().await;
    let mut route = Route::open(&connection, 1, 10, 2).await;
    for write in &writes {
        assert!(matches!(
            settled(&mut route, target, write).await,
            SettledState::Found(call::Outcome {
                disposition: Disposition::Committed { .. },
                ..
            })
        ));
    }
    let commits = Commits::to(&next.database(10));
    let version = commits.version();
    for write in &writes {
        let frame = invoke(&mut route, write).await;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
    }
    assert_eq!(commits.version(), version);
    assert!(matches!(
        settled(&mut route, target, &refused).await,
        SettledState::NotRecorded { .. }
    ));
    next.gate.seal(space.as_str());
    timeout(socket::LIMIT, next.gate.drained(space.as_str()))
        .await
        .unwrap();
    assert_eq!(next.gate.in_flight(space.as_str()), 0);
    next.stop().await;
    host.stop().await;
}

/// The files under `dir` that this process holds open.
#[cfg(target_os = "linux")]
fn open_files(dir: &Path) -> Vec<PathBuf> {
    let dir = dir.canonicalize().unwrap();
    fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|fd| fs::read_link(fd.ok()?.path()).ok())
        .filter(|file| file.starts_with(&dir))
        .collect()
}

/// Copies `files` into the same places under `to`, a directory root that
/// `from` holds.
fn copy_into(from: &Path, to: &Path, files: &[PathBuf]) {
    for file in files {
        let target = to.join(file.strip_prefix(from).unwrap());
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        if file.is_dir() {
            copy(file, &target);
        } else {
            fs::copy(file, target).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_evicted_space_closes_its_files_and_moves_with_them_alone() {
    let host = Host::start().await;
    for n in [10, 11] {
        host.gate.open(space(n).as_str(), 1);
    }
    let space = space(10);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    let mut watcher = Route::open(&connection, 1, 10, 1).await;
    let ServerMessage::First(_) =
        ServerMessage::decode(&watcher.exchange(subscription(target, 3)).await).unwrap()
    else {
        panic!("Subscription refused")
    };
    let mut writes = vec![];
    for n in 2..5 {
        writes.push(commit(&mut route, target, n, grant(n + 10)).await);
    }
    let (local, token) =
        socket::open_kind(format!("ws://{}/ws", host.http), 1, ClientKind::Row).await;
    assert_eq!(upload(&host, token, 10).await, 200);
    // Another space on the same host stays as it is.
    let mut other = Route::open(&connection, 1, 11, 1).await;
    let elsewhere = (id(11), created(&mut other, 11).await);
    let data = &host.own_files(10)[1];
    #[cfg(target_os = "linux")]
    assert!(!open_files(data).is_empty());

    host.gate.seal(space.as_str());
    host.spaces.evict_space(space.as_str()).await.unwrap();
    #[cfg(target_os = "linux")]
    assert_eq!(open_files(data), Vec::<PathBuf>::new());
    let wal = data.join("space.sqlite-wal");
    assert!(fs::metadata(&wal).map_or(true, |wal| wal.len() == 0));
    let closed = GateRefusal::GateClosed { current: Some(1) };
    assert_eq!(watcher.refused_after_messages().await, closed);
    assert_eq!(route.refused().await, closed);
    // Evicting again finds nothing open.
    host.spaces.evict_space(space.as_str()).await.unwrap();

    // A fresh root imports the space from its own files alone.
    let moved = tempfile::tempdir().unwrap();
    let root = host.dir.path().join("directory");
    copy_into(&root, &moved.path().join("directory"), &host.own_files(10));
    let next = Host::serve(moved).await;
    next.gate.open(space.as_str(), 2);
    let (_next_endpoint, next_connection) = next.router().await;
    let mut moved_route = Route::open(&next_connection, 1, 10, 2).await;
    for write in &writes {
        assert!(matches!(
            settled(&mut moved_route, target, write).await,
            SettledState::Found(call::Outcome {
                disposition: Disposition::Committed { .. },
                ..
            })
        ));
    }
    commit(&mut moved_route, target, 5, grant(15)).await;
    next.stop().await;

    // The first host reopens the space from its files once readmitted.
    host.gate.open(space.as_str(), 2);
    let mut reopened = Route::open(&connection, 1, 10, 2).await;
    for write in &writes {
        assert!(matches!(
            settled(&mut reopened, target, write).await,
            SettledState::Found(_)
        ));
    }
    let ServerMessage::First(_) =
        ServerMessage::decode(&reopened.exchange(subscription(target, 4)).await).unwrap()
    else {
        panic!("Subscription refused")
    };
    let later = commit(&mut reopened, target, 6, grant(16)).await;
    assert!(matches!(
        settled(&mut reopened, target, &later).await,
        SettledState::Found(_)
    ));
    commit(&mut other, elsewhere, 7, grant(17)).await;
    drop(local);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_space_the_gate_refuses_is_evicted() {
    let host = Host::start().await;
    let space = space(10);
    assert!(host.spaces.evict_space("did:example:10").await.is_err());
    host.gate.open(space.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    commit(&mut route, target, 1, grant(3)).await;
    #[cfg(target_os = "linux")]
    let data = &host.own_files(10)[1];
    #[cfg(target_os = "linux")]
    let open = open_files(data);

    let error = host.spaces.evict_space(space.as_str()).await.unwrap_err();
    assert!(error.to_string().contains("refuses"), "{error}");
    #[cfg(target_os = "linux")]
    assert_eq!(open_files(data), open);
    commit(&mut route, target, 2, grant(4)).await;

    let spaces = host.spaces.clone();
    host.stop().await;
    let error = spaces.evict_space(space.as_str()).await.unwrap_err();
    assert!(error.to_string().contains("stopped"), "{error}");
}

/// Whether `root`'s `records`, `data` and `restore` trees hold nothing.
fn trees_empty(root: &Path) -> bool {
    ["records", "data", "restore"]
        .iter()
        .all(|tree| fs::read_dir(root.join(tree)).unwrap().next().is_none())
}

/// Space `n`'s own files under `root`, a root it is mounted at.
fn mounted_files(root: &Path, n: u8) -> [PathBuf; 3] {
    ["records", "data", "restore"].map(|tree| sharded_path(&root.join(tree), id(n)))
}

/// Replaces `to`'s contents with a copy of `from`'s.
fn replace_with(from: &Path, to: &Path) {
    fs::remove_dir_all(to).unwrap();
    copy(from, to);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mounted_space_keeps_its_files_under_its_own_root_wherever_it_moves() {
    let host = Host::start().await;
    let mounts = tempfile::tempdir().unwrap();
    let (first, second) = (mounts.path().join("first"), mounts.path().join("second"));
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    // A control no server has attached to waits; one a server has
    // attached to resolves, and acts on its spaces.
    let unserved = SpaceControl::default();
    assert!(poll!(std::pin::pin!(unserved.attached())).is_pending());
    timeout(socket::LIMIT, host.spaces.attached())
        .await
        .unwrap();
    let space = space(10);
    assert!(
        host.spaces
            .mount_space("did:example:10", first.clone())
            .await
            .is_err()
    );
    let link = mounts.path().join("link");
    std::os::unix::fs::symlink(&first, &link).unwrap();
    assert!(host.spaces.mount_space(space.as_str(), link).await.is_err());
    host.spaces
        .mount_space(space.as_str(), first.clone())
        .await
        .unwrap();
    // Again at the same root is a no-op; at another, refused.
    host.spaces
        .mount_space(space.as_str(), first.clone())
        .await
        .unwrap();
    let error = host
        .spaces
        .mount_space(space.as_str(), second.clone())
        .await;
    assert!(error.unwrap_err().to_string().contains("another root"));

    host.gate.open(space.as_str(), 1);
    host.gate.open(self::space(11).as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    let mut writes = vec![];
    for n in 2..5 {
        writes.push(commit(&mut route, target, n, grant(n + 10)).await);
    }
    // Another space, at the host's root, is open: it cannot be mounted.
    let mut other = Route::open(&connection, 1, 11, 1).await;
    let elsewhere = (id(11), created(&mut other, 11).await);
    let other_root = mounts.path().join("other");
    fs::create_dir_all(&other_root).unwrap();
    let error = host
        .spaces
        .mount_space(self::space(11).as_str(), other_root)
        .await;
    assert!(error.unwrap_err().to_string().contains("open"));

    let own = mounted_files(&first, 10);
    assert!(own.iter().all(|path| path.exists()), "{own:?}");
    assert!(host.own_files(10).iter().all(|path| !path.exists()));
    #[cfg(target_os = "linux")]
    assert!(!open_files(&first).is_empty());
    // Only a space the gate refuses and that is not open is unmounted.
    let error = host.spaces.unmount_space(space.as_str()).await.unwrap_err();
    assert!(error.to_string().contains("refuses"), "{error}");
    host.gate.seal(space.as_str());
    let error = host.spaces.unmount_space(space.as_str()).await.unwrap_err();
    assert!(error.to_string().contains("evict"), "{error}");
    host.spaces.evict_space(space.as_str()).await.unwrap();
    #[cfg(target_os = "linux")]
    assert_eq!(open_files(&first), Vec::<PathBuf>::new());
    host.spaces.unmount_space(space.as_str()).await.unwrap();
    host.spaces.unmount_space(space.as_str()).await.unwrap();

    // Another host mounts a copy of the root, serves the space from it and
    // lets it go.
    replace_with(&first, &second);
    let next = Host::start().await;
    next.spaces.attached().await;
    next.spaces
        .mount_space(space.as_str(), second.clone())
        .await
        .unwrap();
    next.gate.open(space.as_str(), 2);
    let (_next_endpoint, next_connection) = next.router().await;
    let mut moved = Route::open(&next_connection, 1, 10, 2).await;
    for write in &writes {
        assert!(matches!(
            settled(&mut moved, target, write).await,
            SettledState::Found(call::Outcome {
                disposition: Disposition::Committed { .. },
                ..
            })
        ));
    }
    let there = commit(&mut moved, target, 5, grant(15)).await;
    next.gate.seal(space.as_str());
    next.spaces.evict_space(space.as_str()).await.unwrap();
    #[cfg(target_os = "linux")]
    assert_eq!(open_files(&second), Vec::<PathBuf>::new());
    next.spaces.unmount_space(space.as_str()).await.unwrap();
    assert!(trees_empty(&next.dir.path().join("directory")));
    next.stop().await;

    // Back on the first host, at its old root, with what the other wrote.
    replace_with(&second, &first);
    host.spaces
        .mount_space(space.as_str(), first.clone())
        .await
        .unwrap();
    host.gate.open(space.as_str(), 3);
    let mut back = Route::open(&connection, 1, 10, 3).await;
    for write in writes.iter().chain([&there]) {
        assert!(matches!(
            settled(&mut back, target, write).await,
            SettledState::Found(_)
        ));
    }
    let later = commit(&mut back, target, 6, grant(16)).await;
    assert!(matches!(
        settled(&mut back, target, &later).await,
        SettledState::Found(_)
    ));
    commit(&mut other, elsewhere, 7, grant(17)).await;
    // Nothing of the mounted space ever reached the host's own trees.
    for path in host.own_files(10) {
        assert!(!path.exists(), "{path:?}");
    }
    host.gate.seal(self::space(11).as_str());
    host.spaces
        .evict_space(self::space(11).as_str())
        .await
        .unwrap();
    for path in host.own_files(11) {
        assert!(path.exists(), "{path:?}");
    }
    host.stop().await;
}

/// A routed session on space `n` that principal `signer` opens under `link`,
/// with the proof a router passes on.
async fn delegated(
    host: &Host,
    connection: &quinn::Connection,
    signer: u8,
    link: &Delegation,
    n: u8,
) -> Route {
    let (signer, router, nonce) = (key(signer), key(98).did().to_string(), [0x61; 16]);
    let authority = host.http.to_string();
    let anchor =
        commonfabric_core_identity::session_anchor(&router, &nonce, &nonce, signer.public_key());
    let opened = signer
        .try_sign_cose(&open_bytes(&nonce, &router, &authority))
        .unwrap();
    let principal = match link.kind {
        Kind::ActsFor => &link.delegate,
        Kind::Represents => &link.issuer,
    };
    let header = StreamOpenHeader {
        session_id: link.id,
        principal: PrincipalId(principal.digest()),
        space: space(n),
        target_epoch: 1,
        binding: Some(SessionBinding {
            slot: 1,
            anchor,
            render_validity_ms: 60_000,
            public_key: Box::new(*signer.public_key()),
        }),
        extensions: BTreeMap::new(),
    }
    .with_binding_proof(
        SessionBinding::encode_open_proof(&router, &authority, &nonce, &nonce, &opened).unwrap(),
    )
    .with_delegation(&interconnect::SessionDelegation {
        chain: vec![link.encode().unwrap()],
        scope: None,
        reads_for: None,
    })
    .unwrap();
    let (mut send, recv) = connection.open_bi().await.unwrap();
    send.write_all(&header.encode()).await.unwrap();
    Route { send, recv }
}

/// Whether the session is open and reads `view` of `target`.
async fn reads(route: &mut Route, target: Target, view: u32) -> bool {
    let request = subscription(target, view);
    if interconnect::write_frame(&mut route.send, &request)
        .await
        .is_err()
    {
        return false;
    }
    match interconnect::read_frame(&mut route.recv, MAX_HOST_FRAME).await {
        Ok(Some(frame)) => matches!(
            HostMsg::decode(&frame),
            Ok(HostMsg::Crab(message))
                if matches!(ServerMessage::decode(&message), Ok(ServerMessage::First(_)))
        ),
        _ => false,
    }
}

/// How the files of a home return to a host that evicted it.
#[derive(Clone, Copy, PartialEq)]
enum Return {
    /// The host unmounts the home and mounts it again.
    Remounted,
    /// The home stays mounted, and the host mounts it at the same root.
    SameRoot,
    /// The host keeps the home under its own root, and nothing mounts it.
    OwnRoot,
    /// As `OwnRoot`, while the host is stopped.
    WhileStopped,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_moved_home_brings_the_revocations_that_another_host_recorded() {
    move_home(Return::Remounted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_home_mounted_again_at_the_same_root_brings_its_revocations() {
    move_home(Return::SameRoot).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_home_that_returns_under_the_root_of_its_host_brings_its_revocations() {
    move_home(Return::OwnRoot).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_home_that_returns_while_its_host_is_stopped_brings_its_revocations() {
    move_home(Return::WhileStopped).await;
}

/// T-IDENT-6. The home of principal 1 moves to another host, which records the
/// revocation of an agent's link, and back to the first.
async fn move_home(how: Return) {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_identity::{Revocation, Target as Revoked};

    let mut host = Host::start().await;
    host.serving().await;
    let mounts = tempfile::tempdir().unwrap();
    let (first, second) = (mounts.path().join("first"), mounts.path().join("second"));
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let home = space(1);
    let mounted = matches!(how, Return::Remounted | Return::SameRoot);
    if mounted {
        let mount = host.spaces.mount_space(home.as_str(), first.clone());
        mount.await.unwrap();
    }
    for n in [1, 10] {
        host.gate.open(space(n).as_str(), 1);
    }
    let (mut _endpoint, mut connection) = host.router().await;
    let mut owner = Route::open(&connection, 1, 1, 1).await;
    let at_home = (id(1), created(&mut owner, 1).await);
    let mut other = Route::open(&connection, 1, 10, 1).await;
    let elsewhere = (id(10), created(&mut other, 10).await);

    let start = now() / 1000 * 1000;
    let issue = |delegate, kind| {
        let (delegate, server) = (key(delegate).did().clone(), key(98).did().clone());
        let end = Some(start + 30 * 86_400_000);
        Delegation::issue(
            &key(1),
            delegate,
            Some(server),
            kind,
            Scope::ALL,
            start,
            end,
        )
        .unwrap()
    };
    let (agent, device) = (issue(4, Kind::ActsFor), issue(5, Kind::Represents));
    let mut agents = delegated(&host, &connection, 4, &agent, 10).await;
    let mut devices = delegated(&host, &connection, 5, &device, 10).await;
    assert!(reads(&mut agents, elsewhere, 3).await);
    assert!(reads(&mut devices, elsewhere, 3).await);

    host.gate.seal(home.as_str());
    host.spaces.evict_space(home.as_str()).await.unwrap();
    if how == Return::Remounted {
        host.spaces.unmount_space(home.as_str()).await.unwrap();
    }
    let own_root = host.dir.path().join("directory");
    if mounted {
        replace_with(&first, &second);
    } else {
        copy_into(&own_root, &second, &host.own_files(1));
    }
    let next = Host::start().await;
    next.serving().await;
    next.spaces
        .mount_space(home.as_str(), second.clone())
        .await
        .unwrap();
    next.gate.open(home.as_str(), 2);
    let (_next_endpoint, next_connection) = next.router().await;
    let mut moved = Route::open(&next_connection, 1, 1, 2).await;
    let proof = Revocation::sign(&key(1), key(1).did().clone(), Revoked::Id(agent.id)).unwrap();
    let revoke = EventMessage {
        handler: SpaceVerbId::RevokeDelegation as u32,
        arguments: arguments(&BTreeMap::from([(
            1,
            StoreValue::Bytes(proof.encode().unwrap()),
        )]))
        .unwrap(),
        ..event(at_home, 2, grant(11), None)
    };
    let frame = invoke(&mut moved, &revoke).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    next.gate.seal(home.as_str());
    next.spaces.evict_space(home.as_str()).await.unwrap();
    next.stop().await;

    if mounted {
        replace_with(&second, &first);
        let mount = host.spaces.mount_space(home.as_str(), first.clone());
        mount.await.unwrap();
        // The agent sends nothing. The host ends its session by itself.
        let ended = timeout(socket::LIMIT, async {
            while let Some(HostMsg::Crab(_)) = agents.next().await {}
        });
        assert!(ended.await.is_ok(), "The agent's session stays open");
    } else {
        let data = host.own_files(1)[1].clone();
        let bring_back = || {
            fs::remove_dir_all(&data).unwrap();
            copy(&second, &own_root);
        };
        if how == Return::WhileStopped {
            let dir = host.leave().await;
            bring_back();
            host = Host::serve(dir).await;
            host.serving().await;
            host.gate.open(space(10).as_str(), 1);
            (_endpoint, connection) = host.router().await;
        } else {
            bring_back();
        }
    }
    host.gate.open(home.as_str(), 3);
    let used = reads(&mut agents, elsewhere, 4).await;
    let mut again = delegated(&host, &connection, 4, &agent, 10).await;
    let admitted = reads(&mut again, elsewhere, 3).await;
    assert_eq!((used, admitted), (false, false));
    // The home's other delegation holds, in the open session and in a new one.
    if how != Return::WhileStopped {
        assert!(reads(&mut devices, elsewhere, 4).await);
    }
    let mut devices = delegated(&host, &connection, 5, &device, 10).await;
    assert!(reads(&mut devices, elsewhere, 3).await);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_copy_of_a_mounted_space_opens_with_every_committed_write() {
    let host = Host::start().await;
    let mounts = tempfile::tempdir().unwrap();
    let (live, copied) = (mounts.path().join("live"), mounts.path().join("copied"));
    fs::create_dir_all(&live).unwrap();
    host.spaces.attached().await;
    let space = space(10);
    host.spaces
        .mount_space(space.as_str(), live.clone())
        .await
        .unwrap();
    host.gate.open(space.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    let mut writes = vec![];
    for n in 2..6 {
        writes.push(commit(&mut route, target, n, grant(n + 10)).await);
    }
    // Committed, open and never evicted: the rows are still in the WAL, as
    // a snapshot of a live dataset (or one a crashed host left) has them.
    let data = &mounted_files(&live, 10)[1];
    let wal = data.join("space.sqlite-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0);
    assert!(data.join("space.sqlite-shm").exists());
    copy(&live, &copied);
    assert!(
        fs::metadata(mounted_files(&copied, 10)[1].join("space.sqlite-wal"))
            .unwrap()
            .len()
            > 0
    );

    let next = Host::start().await;
    next.spaces.attached().await;
    next.spaces
        .mount_space(space.as_str(), copied.clone())
        .await
        .unwrap();
    next.gate.open(space.as_str(), 2);
    let (_next_endpoint, next_connection) = next.router().await;
    let mut moved = Route::open(&next_connection, 1, 10, 2).await;
    for write in &writes {
        assert!(matches!(
            settled(&mut moved, target, write).await,
            SettledState::Found(call::Outcome {
                disposition: Disposition::Committed { .. },
                ..
            })
        ));
    }
    let later = commit(&mut moved, target, 6, grant(16)).await;
    assert!(matches!(
        settled(&mut moved, target, &later).await,
        SettledState::Found(_)
    ));
    assert!(trees_empty(&next.dir.path().join("directory")));
    next.stop().await;
    host.stop().await;
}

/// Every file under `paths`, with its bytes and when it last changed.
fn snapshot(paths: &[PathBuf]) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut files = BTreeMap::new();
    for path in paths {
        if path.is_dir() {
            let entries = fs::read_dir(path).unwrap();
            let children: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
            files.extend(snapshot(&children));
        } else {
            let modified = fs::metadata(path).unwrap().modified().unwrap();
            files.insert(path.clone(), (fs::read(path).unwrap(), modified));
        }
    }
    files
}

/// Makes `dir` and everything in it read-only, or writable again.
#[cfg(unix)]
fn read_only(dir: &Path, on: bool) {
    use std::os::unix::fs::PermissionsExt;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        fs::set_permissions(
            &path,
            fs::Permissions::from_mode(if on { 0o444 } else { 0o644 }),
        )
        .unwrap();
    }
    fs::set_permissions(
        dir,
        fs::Permissions::from_mode(if on { 0o555 } else { 0o755 }),
    )
    .unwrap();
}

/// Makes space `n` under `root`, a server's root that no server serves yet,
/// owned by principal 1 and running `plan` as its root, whose instance it
/// returns.
fn rooted(root: &Path, n: u8, plan: &ExecutablePlan) -> [u8; 32] {
    let principal = PrincipalId(id(1));
    let mut genesis = Genesis {
        space_id: id(n),
        first_owner: principal.0,
        created_at_ms: 7,
        root: Some(plan.header.lineage),
        signature: vec![],
        space_key: vec![],
    };
    genesis.sign(&key(n)).unwrap();
    let policy = CreationPolicy {
        creators: [(did(&id(1)), 4)].into(),
        ..Default::default()
    };
    let created = Directory::open(root, policy)
        .unwrap()
        .create(principal, &genesis)
        .unwrap();
    assert!(matches!(created, CreateResult::Created { .. }));
    let mut store =
        Store::open(sharded_path(&root.join("data"), id(n)).join("space.sqlite")).unwrap();
    store.install_plan(plan).unwrap();
    let session = core::Session {
        principal,
        session_signing_key: principal.0,
        acts_for: false,
    };
    let root = core::SpaceInstance::open(store, false)
        .unwrap()
        .instantiate(session, plan.header.lineage, &Default::default(), true, 8)
        .unwrap();
    *root.instance_id.as_bytes()
}

/// Space `n`'s rows of the fixture's relation, by identifier, read from
/// `root`, where no server holds its files.
fn rows_under(root: &Path, n: u8) -> BTreeSet<[u8; 32]> {
    let file = sharded_path(&root.join("data"), id(n)).join("space.sqlite");
    let store = Store::open(file).unwrap();
    let relation = RelationKey {
        lineage: fixture::fixture().header.lineage,
        relation: fixture::REL,
    };
    let rows = store.reader().unwrap().read(|s| s.scan_relation(relation));
    store.park().unwrap();
    rows.unwrap().into_iter().map(|row| row.id).collect()
}

/// Commits one row of the fixture's relation at each of `times`, each an
/// event of principal 1 in a batch of its own stamped with that time, and
/// returns each row and batch. Written offline, as a directory stamps each
/// batch with its wall clock, to the second, and has no clock to set.
fn add_rows_at(root: &Path, n: u8, instance: [u8; 32], times: &[i64]) -> Vec<([u8; 32], u64)> {
    let file = sharded_path(&root.join("data"), id(n)).join("space.sqlite");
    let plan = fixture::fixture();
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: fixture::REL,
    };
    let hash = executable_hash(&plan).unwrap().0;
    let target = EventTarget {
        instance,
        handler: fixture::HANDLER.0,
        owning_row: None,
    };
    // The server's restore journal learns the bound when it opens the space.
    let mut admission = EventAdmission::open(
        Store::open(file).unwrap(),
        Default::default(),
        0,
        |_| Ok(()),
    )
    .unwrap();
    let events: Vec<_> = times
        .iter()
        .map(|&time| {
            let Admission::New(event) = admission
                .admit(PrincipalId(id(1)), target, None, time, time)
                .unwrap()
            else {
                panic!("Expected a new event")
            };
            event.queue(hash, vec![], None, time, [0; 32])
        })
        .collect();
    let mut store = admission.into_store();
    let indexes = store.indexes(relation).unwrap();
    let mut sequencer = Sequencer::open(&mut store, Default::default()).unwrap();
    let mut written = vec![];
    for (event, &time) in events.into_iter().zip(times) {
        let row = binding::Row {
            id: content_hash(&time.to_le_bytes()),
            partition: 0,
            owner: instance,
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 1,
            occurrence: None,
            fields: [(fixture::KEY.0, StoreValue::Int(7))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: indexes.iter().map(|&index| (index, 0)).collect(),
        };
        let id = row.id;
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((relation, row));
        let mut overlay = Some(overlay);
        let report = sequencer
            .submit(
                vec![event],
                &mut |_: &_, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
                BatchOptions {
                    coarse_time_ms: time,
                    ..Default::default()
                },
            )
            .unwrap();
        written.push((id, report.durable.batch));
    }
    drop(sequencer);
    store.park().unwrap();
    written
}

/// The ingress bound in space `n`'s restore journal under `root`: its
/// checkpoint's, or a later one its log of entries has recorded since.
fn journal_bound(root: &Path, n: u8) -> u64 {
    let path = &mounted_files(root, n)[2];
    let checkpoint: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let entries = rusqlite::Connection::open_with_flags(path.with_extension("entries"), flags);
    let logged: u64 = entries
        .unwrap()
        .query_row("SELECT coalesce(max(bound), 0) FROM bounds", [], |r| {
            r.get(0)
        })
        .unwrap();
    checkpoint["ingress"].as_u64().unwrap().max(logged)
}

/// Lets `route`'s session name `instance`, as a session does once the host
/// has described it.
async fn introduce(route: &mut impl Session, (space, instance): Target) {
    let describe = Describe {
        request_id: 3,
        space,
        instance,
    };
    let reply = route.exchange(describe.encode().unwrap()).await;
    assert!(Described::decode(&reply).is_some());
}

/// Adds a row with the fixture's handler, as client event `n`.
async fn add_row(route: &mut impl Session, (space, instance): Target, n: u8) {
    let plan = fixture::fixture();
    let bytes = Core::encode_event(&RowEvent {
        subscription: 0,
        id: vec![n; 16],
        space: space.to_vec(),
        instance: instance.to_vec(),
        plan: executable_hash(&plan).unwrap(),
        handler: fixture::HANDLER,
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        spare_values: Default::default(),
        created_at: now() as f64,
        owning_row: None,
        provenance: Default::default(),
        arguments: [(
            0,
            Datum::new(ExecValue::Int(7), LabelDictionary::new().public()),
        )]
        .into(),
        dependencies: vec![],
    })
    .unwrap();
    let Ok(ClientMessage::Event(event)) = ClientMessage::decode(&bytes) else {
        panic!("Not an event")
    };
    let frame = invoke(route, &event).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rewound_copy_of_a_space_serves_its_rows_as_of_the_target_time() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("directory");
    let instance = rooted(&root, 10, &fixture::fixture());
    let target = (id(10), instance);
    // Five rows, each a second apart in the last minute, then one the
    // server adds at its own time.
    let second = i64::try_from(now()).unwrap() / 1000 * 1000 - 60_000;
    let times: Vec<_> = (1..=5).map(|i| second + i * 1000).collect();
    let written = add_rows_at(&root, 10, instance, &times);
    let host = Host::serve(dir).await;
    let space = space(10);
    host.gate.open(space.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    introduce(&mut route, target).await;
    add_row(&mut route, target, 6).await;

    // A copy of the live space's own files, its rows still in the WAL, as a
    // snapshot of its dataset has them.
    let own = host.own_files(10);
    let repro = tempfile::tempdir().unwrap();
    copy_into(&root, repro.path(), &own);
    host.gate.seal(space.as_str());
    host.spaces.evict_space(space.as_str()).await.unwrap();
    let original = snapshot(&own);

    let report = interconnect::rewind_space_root(repro.path(), space.as_str(), times[2]).unwrap();
    assert_eq!(report.target_ms, times[2]);
    // The batch at exactly the target time is kept.
    assert_eq!(report.target_batch, written[2].1);
    assert!(report.head_batch_before > written[4].1);
    assert_eq!(
        report.rewound_batches,
        report.head_batch_before - report.target_batch
    );
    assert!(!report.floor_hit);
    assert_eq!(report.batch, Some(report.head_batch_before + 1));
    assert!(report.removed >= 3, "{report:?}");
    // Nothing else of the space was touched, and the copy is closed and
    // checkpointed, ready to serve.
    assert_eq!(snapshot(&own), original);
    let data = &mounted_files(repro.path(), 10)[1];
    let wal = data.join("space.sqlite-wal");
    assert!(fs::metadata(&wal).map_or(true, |wal| wal.len() == 0));
    #[cfg(target_os = "linux")]
    assert_eq!(open_files(repro.path()), Vec::<PathBuf>::new());
    // The restore journal holds the ingress bound the rewind reserved up to.
    let store = Store::open(data.join("space.sqlite")).unwrap();
    assert_eq!(
        journal_bound(repro.path(), 10),
        reserved_bound(&store).unwrap()
    );
    store.park().unwrap();
    // Naming a space that is not there changes nothing.
    assert!(interconnect::rewind_space_root(repro.path(), self::space(11).as_str(), 0).is_err());
    assert!(interconnect::rewind_space_root(repro.path(), "did:example:10", 0).is_err());

    // Another server serves the rewound copy and adds to it.
    let next = Host::start().await;
    next.spaces.attached().await;
    next.spaces
        .mount_space(space.as_str(), repro.path().to_owned())
        .await
        .unwrap();
    next.gate.open(space.as_str(), 2);
    let (_next_endpoint, next_connection) = next.router().await;
    let mut moved = Route::open(&next_connection, 1, 10, 2).await;
    introduce(&mut moved, target).await;
    add_row(&mut moved, target, 7).await;
    next.gate.seal(space.as_str());
    next.spaces.evict_space(space.as_str()).await.unwrap();
    next.stop().await;
    // The original still holds all six rows, the server's own among them.
    let all = rows_under(&root, 10);
    let kept: BTreeSet<_> = written[..3].iter().map(|(id, _)| *id).collect();
    assert_eq!(all.len(), 6);
    assert!(all.is_superset(&written.iter().map(|(id, _)| *id).collect()));
    // The copy holds the first three and the row added since, and no other.
    let rows = rows_under(repro.path(), 10);
    assert!(rows.is_superset(&kept), "{rows:?}");
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows.is_disjoint(&all.difference(&kept).copied().collect()));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_recovers_a_space_only_once_the_gate_admits_it() {
    let host = Host::start().await;
    let space = space(10);
    host.gate.open(space.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    let mut writes = vec![];
    for n in 1..4 {
        writes.push(commit(&mut route, target, n, grant(n + 10)).await);
    }
    // The space is still open: this is what a crash leaves.
    let crashed = tempfile::tempdir().unwrap();
    copy(
        &host.dir.path().join("directory"),
        &crashed.path().join("directory"),
    );
    host.stop().await;

    let root = crashed.path().join("directory");
    let own = ["records", "data", "restore"].map(|tree| sharded_path(&root.join(tree), id(10)));
    let wal = own[1].join("space.sqlite-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0, "No WAL to recover");
    let before = snapshot(&own);
    // Recovering the space would have to write to its data directory.
    #[cfg(unix)]
    read_only(&own[1], true);
    let next = Host::serve(crashed).await;
    next.serving().await;
    let (_endpoint, connection) = next.router().await;
    let mut early = Route::open(&connection, 1, 10, 1).await;
    assert_eq!(
        early.refused().await,
        GateRefusal::GateClosed { current: None }
    );
    #[cfg(unix)]
    read_only(&own[1], false);
    assert_eq!(snapshot(&own), before);

    next.gate.open(space.as_str(), 2);
    let mut route = Route::open(&connection, 1, 10, 2).await;
    for write in &writes {
        assert!(matches!(
            settled(&mut route, target, write).await,
            SettledState::Found(call::Outcome {
                disposition: Disposition::Committed { .. },
                ..
            })
        ));
    }
    commit(&mut route, target, 4, grant(14)).await;
    next.stop().await;
}

/// The gate admits a routed request at the stream's epoch, not at whatever
/// epoch the host now serves: once the space has moved on, a request on a
/// stream the router opened at the older epoch is refused, even before the
/// stream hears of the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_routed_request_is_admitted_only_at_its_streams_epoch() {
    let host = Host::start().await;
    let space = space(10);
    host.gate.open(space.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut setup = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut setup, 10).await);
    commit(&mut setup, target, 1, grant(3)).await;
    let write = signed(&mut setup, target, 2, grant(4)).await;
    // The stream subscribes to no change, and is served before the space
    // moves on: its query is answered.
    host.gate.muted.store(true, Ordering::SeqCst);
    let mut stale = Route::open(&connection, 1, 10, 1).await;
    assert!(matches!(
        settled(&mut stale, target, &write).await,
        SettledState::NotRecorded { .. }
    ));
    host.gate.open(space.as_str(), 2);
    stale
        .send(ClientMessage::Event(write.clone()).encode().unwrap())
        .await;
    assert_eq!(
        timeout(socket::LIMIT, stale.refused()).await.unwrap(),
        GateRefusal::StaleEpoch { current: 2 }
    );
    let mut reader = Route::open(&connection, 1, 10, 2).await;
    assert!(matches!(
        settled(&mut reader, target, &write).await,
        SettledState::NotRecorded { .. }
    ));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_seal_during_a_streams_opening_refuses_it_while_idle() {
    let host = Host::start().await;
    let space = space(10);
    let (_endpoint, connection) = host.router().await;
    // The seal lands after each check the server makes as the stream opens.
    for epoch in 1..=2 {
        host.gate.open(space.as_str(), epoch);
        host.gate.seal_after.store(epoch as usize, Ordering::SeqCst);
        let mut idle = Route::open(&connection, 1, 10, epoch).await;
        assert_eq!(
            timeout(socket::LIMIT, idle.refused()).await.unwrap(),
            GateRefusal::GateClosed {
                current: Some(epoch)
            }
        );
        assert_eq!(host.gate.seal_after.load(Ordering::SeqCst), 0);
    }
    host.stop().await;
}

/// Uploads one byte to space `n`, returning the HTTP status.
async fn upload(host: &Host, token: [u8; 32], n: u8) -> u16 {
    post(host, token, n, "upload", "image/png", "x").await
}

/// Asks for a file at a place in space `n` that holds none, returning the HTTP
/// status.
async fn fetch(host: &Host, token: [u8; 32], n: u8) -> u16 {
    let space = socket::hex(&id(n));
    let at = serde_json::json!({
        "space": space, "instance": space, "row": space, "view": 1, "column": 1, "path": [],
    });
    post(host, token, n, "fetch", "application/json", &at.to_string()).await
}

async fn post(host: &Host, token: [u8; 32], n: u8, path: &str, kind: &str, body: &str) -> u16 {
    let mut stream = TcpStream::connect(host.http).await.unwrap();
    let request = format!(
        "POST /api/{path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n\
         Authorization: Bearer {}\r\nX-CF-Space: {}\r\n\
         Content-Type: {kind}\r\nConnection: close\r\n\r\n{body}",
        host.http,
        body.len(),
        socket::hex(&token),
        socket::hex(&id(n)),
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut reply = vec![];
    stream.read_to_end(&mut reply).await.unwrap();
    std::str::from_utf8(&reply[9..12]).unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gate_refuses_spaces_to_the_session_socket_and_uploads() {
    let host = Host::start().await;
    let space = space(10);
    let url = format!("ws://{}/ws", host.http);
    let (mut local, token) = socket::open_kind(url, 1, ClientKind::Row).await;
    let refused_creation = |reply: &[u8]| {
        matches!(
            Created::decode(reply).unwrap().result,
            CreateResult::Busy { .. }
        )
    };
    // The host has no view of the space yet.
    assert!(refused_creation(&local.exchange(create(10)).await));
    assert_eq!(upload(&host, token, 10).await, 503);
    assert!(!host.database(10).exists());

    host.gate.open(space.as_str(), 1);
    let target = (id(10), created(&mut local, 10).await);
    commit(&mut local, target, 1, grant(3)).await;
    assert_eq!(upload(&host, token, 10).await, 200);
    assert_eq!(fetch(&host, token, 10).await, 404);
    let write = signed(&mut local, target, 2, grant(4)).await;
    timeout(socket::LIMIT, host.gate.drained(space.as_str()))
        .await
        .unwrap();

    let files = host.database(10).with_file_name("files.sqlite");
    let commits = [Commits::to(&host.database(10)), Commits::to(&files)];
    let versions = || commits.each_ref().map(Commits::version);
    let before = versions();
    for close in [GateTable::seal, GateTable::forget] {
        close(&host.gate, space.as_str());
        let frame = invoke(&mut local, &write).await;
        assert!(matches!(frame.outcomes[0].kind, Outcome::Busy { .. }));
        assert!(refused_creation(&local.exchange(create(10)).await));
        let query = OutcomeQuery {
            request_id: 7,
            space_id: target.0,
            target: write.outcome_target().unwrap(),
            client_event_id: write.client_event_id.clone().try_into().unwrap(),
        };
        for request in [subscription(target, 2), query.encode().unwrap()] {
            let reply = ServerMessage::decode(&local.exchange(request).await).unwrap();
            assert!(
                matches!(
                    reply,
                    ServerMessage::Refusal(RefusalMessage {
                        reason: Refusal::Busy { .. },
                        ..
                    })
                ),
                "{reply:?}"
            );
        }
        assert_eq!(upload(&host, token, 10).await, 503);
        assert_eq!(fetch(&host, token, 10).await, 503);
        assert_eq!(host.gate.in_flight(space.as_str()), 0);
        assert_eq!(versions(), before);
    }

    // The refusals ran nothing, so the same event commits once readmitted.
    host.gate.open(space.as_str(), 2);
    let frame = invoke(&mut local, &write).await;
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    assert_eq!(upload(&host, token, 10).await, 200);
    let after = versions();
    assert!(after[0] != before[0] && after[1] != before[1]);
    drop(local);
    host.stop().await;
}

#[tokio::test]
async fn a_gate_table_counts_permits_and_never_goes_back_an_epoch() {
    let gate = GateTable::default();
    let (name, other) = ("space", "other");
    let unknown = GateRefusal::GateClosed { current: None };
    assert_eq!(gate.admit_local(name).unwrap_err(), unknown);
    assert_eq!(gate.admit_write(name, 0).unwrap_err(), unknown);
    assert!(poll!(gate.drained(name)).is_ready());

    gate.open(name, 5);
    gate.open(other, 5);
    let stale = GateRefusal::StaleEpoch { current: 5 };
    assert_eq!(gate.admit_write(name, 4).unwrap_err(), stale);
    let routed = gate.admit_write(name, 5).unwrap();
    let local = gate.admit_local(name).unwrap();
    assert_eq!((gate.in_flight(name), gate.in_flight(other)), (2, 0));
    gate.seal(name);
    let sealed = GateRefusal::GateClosed { current: Some(5) };
    assert_eq!(gate.admit_write(name, 5).unwrap_err(), sealed);
    assert_eq!(gate.admit_local(name).unwrap_err(), sealed);
    let mut drained = gate.drained(name);
    assert!(poll!(gate.drained(other)).is_ready());
    drop(routed);
    assert!(poll!(&mut drained).is_pending());
    // Forgetting the space forgets neither its writes nor its epoch.
    gate.forget(name);
    assert!(poll!(&mut drained).is_pending());
    assert_eq!(gate.in_flight(name), 1);
    drop(local);
    assert!(poll!(&mut drained).is_ready());

    let reopened = std::panic::AssertUnwindSafe(|| gate.open(name, 4));
    assert!(std::panic::catch_unwind(reopened).is_err());
    for epoch in [4, 5] {
        assert_eq!(gate.check(name, epoch), Err(unknown));
    }
    gate.open(name, 5);
    assert_eq!(gate.check(name, 5), Ok(()));
    assert_eq!(gate.check(other, 5), Ok(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streams_on_one_connection_are_isolated_sessions() {
    let host = Host::start().await;
    for n in [10, 11] {
        host.gate.open(space(n).as_str(), 1);
    }
    let (_endpoint, connection) = host.router().await;
    let mut writer = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut writer, 10).await);
    let mut watcher = Route::open(&connection, 1, 10, 1).await;
    let mut fenced = Route::open(&connection, 1, 11, 1).await;
    let elsewhere = (id(11), created(&mut fenced, 11).await);
    let mut outsider = Route::open(&connection, 2, 10, 1).await;

    let ServerMessage::First(_) =
        ServerMessage::decode(&watcher.exchange(subscription(target, 3)).await).unwrap()
    else {
        panic!("Subscription refused")
    };
    // Principal 2 is no member of the space: its stream is its own.
    assert!(matches!(
        ServerMessage::decode(&outsider.exchange(subscription(target, 3)).await),
        Ok(ServerMessage::Refusal(_))
    ));
    assert_eq!(host.sessions.active(), 4);

    // Fencing one space and resetting another stream leave the rest as
    // they were.
    host.gate.seal(space(11).as_str());
    assert_eq!(
        fenced.refused().await,
        GateRefusal::GateClosed { current: Some(1) }
    );
    outsider.send.reset(quinn::VarInt::from_u32(1)).unwrap();
    commit(&mut writer, target, 1, grant(3)).await;
    let (frame, _) = FrameMessage::decode_batch(&watcher.crab().await).unwrap();
    assert_eq!(frame.deltas[0].sub_id, 3);
    host.gate.open(space(11).as_str(), 2);
    let mut reopened = Route::open(&connection, 1, 11, 2).await;
    commit(&mut reopened, elsewhere, 2, grant(3)).await;
    host.stop().await;
}

#[test]
fn a_router_attributes_streams_only_to_a_principal_acting_as_itself() {
    let statement = open_bytes(&[4; 16], key(98).did().as_str(), "router.test");
    let open = |signer: u8, chain: Vec<Vec<u8>>, scope: Option<Vec<u8>>| Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [8; 16],
        keys: vec![],
        signing_key: key(signer).public_key().to_vec(),
        signature: key(signer).try_sign1(&statement).unwrap(),
        chain,
        scope,
        client: None,
    };
    assert_eq!(
        verify_routed_open(&open(1, vec![], None), &statement),
        Ok(PrincipalId(id(1)))
    );
    // A proof for another statement, or by another key, proves nothing.
    let other = open_bytes(&[5; 16], key(98).did().as_str(), "router.test");
    assert_eq!(
        verify_routed_open(&open(1, vec![], None), &other),
        Err(Refused::Authentication)
    );
    let mut forged = open(1, vec![], None);
    forged.signing_key = key(2).public_key().to_vec();
    assert_eq!(
        verify_routed_open(&forged, &statement),
        Err(Refused::Authentication)
    );
    // A delegated or narrowed session carries authority a stream header
    // cannot name, so the router may not route it.
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 60_000),
    )
    .unwrap()
    .encode()
    .unwrap();
    assert_eq!(
        verify_routed_open(&open(2, vec![link], None), &statement),
        Err(Refused::Authentication)
    );
    assert_eq!(
        verify_routed_open(&open(1, vec![], Some(vec![0])), &statement),
        Err(Refused::Authentication)
    );
}

/// A deterministic generator, so a failure reproduces.
struct Bytes(u64);

impl Bytes {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn take(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

#[test]
fn decoding_arbitrary_bytes_never_panics_and_round_trips_what_it_accepts() {
    let mut random = Bytes(0x9e37_79b9_7f4a_7c15);
    let header = StreamOpenHeader {
        session_id: [1; 16],
        principal: PrincipalId([2; 32]),
        space: space(10),
        target_epoch: 3,
        binding: None,
        extensions: Default::default(),
    }
    .encode();
    for case in 0..20_000 {
        let bytes = match case % 4 {
            0 => {
                let len = (random.next() % 160) as usize;
                random.take(len)
            }
            // A valid header cut short, or with bytes after it.
            1 => header[..(random.next() as usize % header.len())].to_vec(),
            2 => [header.clone(), random.take(8)].concat(),
            // A valid header with one byte changed.
            _ => {
                let mut bytes = header.clone();
                let at = random.next() as usize % bytes.len();
                bytes[at] = random.next() as u8;
                bytes
            }
        };
        if let Ok((decoded, len)) = StreamOpenHeader::decode(&bytes) {
            assert_eq!(decoded.encode(), bytes[..len]);
            assert_eq!(decoded.space.as_str().len(), 57);
        }
        if let Ok(message) = HostMsg::decode(&bytes) {
            assert_eq!(message.encode(), bytes);
        }
    }
    assert_eq!(
        StreamOpenHeader::decode(&header[..61]),
        Err(WireError::Truncated)
    );
    assert_eq!(
        StreamOpenHeader::decode(&header[..62]),
        Err(WireError::Truncated)
    );
    let mut not_a_did = header.clone();
    not_a_did[62] = b'x';
    assert_eq!(StreamOpenHeader::decode(&not_a_did), Err(WireError::Space));
    for frame in [
        vec![],
        vec![3],
        vec![1, 0],
        vec![2],
        vec![2, 0, 0],
        vec![2, 1, 0],
    ] {
        assert_eq!(HostMsg::decode(&frame), Err(WireError::HostFrame));
    }
}

#[tokio::test]
async fn framing_refuses_oversized_and_truncated_frames() {
    let mut random = Bytes(7);
    for _ in 0..2_000 {
        let len = (random.next() % 24) as usize;
        let bytes = random.take(len);
        let mut reader = bytes.as_slice();
        // Each read either ends cleanly, yields a frame within the limit,
        // or fails; none panics or allocates past the limit.
        while let Ok(Some(frame)) = interconnect::read_frame(&mut reader, 8).await {
            assert!(frame.len() <= 8);
        }
    }
    let oversized = u32::try_from(MAX_FRAME_BYTES + 1).unwrap().to_le_bytes();
    let error = interconnect::read_frame(&mut oversized.as_slice(), MAX_FRAME_BYTES)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let truncated = [5, 0, 0, 0, 1, 2];
    let error = interconnect::read_frame(&mut truncated.as_slice(), 8)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    assert_eq!(
        interconnect::read_frame(&mut [5u8, 0].as_slice(), 8)
            .await
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    let mut written = vec![];
    interconnect::write_frame(&mut written, b"abc")
        .await
        .unwrap();
    assert_eq!(written, [3, 0, 0, 0, b'a', b'b', b'c']);
    assert_eq!(
        interconnect::read_frame(&mut written.as_slice(), 8)
            .await
            .unwrap(),
        Some(b"abc".to_vec())
    );
}

/// Gives a closed space a request of principal 1 that a harness could carry
/// out, and whose answer the pattern has applied. Returns its key.
fn add_answered_request(file: &Path, instance: [u8; 32]) -> [u8; 32] {
    let store = Store::open(file).unwrap();
    let admission = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
    let mut store = Outbox::open(admission).unwrap().into_store();
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.intern_class(Default::default()))
        .unwrap();
    drop(store);
    let binding = Binding {
        idempotent: true,
        response_role: None,
        plan: None,
        response_label: Default::default(),
        instance,
        handler: 1,
        owning_row: None,
    };
    let request = [4; 32];
    let db = rusqlite::Connection::open(file).unwrap();
    db.execute(
        "INSERT INTO outbox(idempotency_key,batch,sink,payload,digest,label,principal,
            expires_at_ms,state,enqueued_at_ms,repeatable,binding)
         VALUES(?,1,zeroblob(32),x'007072697661746520776f726473',zeroblob(32),?,?,?,1,1,0,?)",
        rusqlite::params![
            request,
            class,
            id(1),
            i64::MAX,
            rmp_serde::to_vec_named(&binding).unwrap()
        ],
    )
    .unwrap();
    drop(db);
    let mut store = Store::open(file).unwrap();
    assert!(store.write(|w| w.open_lease(request)).unwrap());
    drop(store);
    let db = rusqlite::Connection::open(file).unwrap();
    db.execute("UPDATE outbox SET state=3", []).unwrap();
    db.execute(
        "INSERT INTO outbox_responses VALUES(?,900000,?,?)",
        rusqlite::params![
            request,
            rmp_serde::to_vec_named(&OutboxResponse::Ok(b"private answer".to_vec())).unwrap(),
            class
        ],
    )
    .unwrap();
    request
}

/// The person removes a request, and the host may not say so before its write
/// permit is finished. The same event has its outcome later.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_request_is_acknowledged_after_the_write_permit() {
    let host = Host::start().await;
    let sp = space(10);
    host.gate.open(sp.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);
    host.gate.seal(sp.as_str());
    host.spaces.evict_space(sp.as_str()).await.unwrap();
    let request = add_answered_request(&host.database(10), target.1);
    host.gate.open(sp.as_str(), 2);

    let named = [(1, StoreValue::Bytes(request.to_vec()))];
    let remove = EventMessage {
        handler: RequestVerb::Remove as u32,
        arguments: arguments(&named.into()).unwrap(),
        ..event(target, 7, SpaceVerb::Leave, None)
    };
    let refusal = GateRefusal::GateClosed { current: Some(2) };
    *host.gate.fail_finish.lock().unwrap() = Some(refusal);
    let mut refused = Route::open(&connection, 1, 10, 2).await;
    refused
        .send(ClientMessage::Event(remove.clone()).encode().unwrap())
        .await;
    assert_eq!(refused.next().await, Some(HostMsg::Refused(refusal)));

    *host.gate.fail_finish.lock().unwrap() = None;
    let mut route = Route::open(&connection, 1, 10, 2).await;
    let frame = invoke(&mut route, &remove).await;
    assert!(
        matches!(&frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    let db = rusqlite::Connection::open(host.database(10)).unwrap();
    let left = db.query_row(
        "SELECT (SELECT count(*) FROM outbox_leases WHERE phase<>4),length(payload),
            instr(response,'private') FROM outbox JOIN outbox_responses USING(request_id)",
        [],
        |r| Ok([r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?]),
    );
    assert_eq!(left.unwrap(), [0, 0, 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_write_guard_finish_never_acknowledges_committed() {
    let host = Host::start().await;
    let sp = space(10);
    host.gate.open(sp.as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut setup = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut setup, 10).await);
    let write_routed = signed(&mut setup, target, 1, grant(3)).await;
    let write_local = signed(&mut setup, target, 2, grant(4)).await;
    timeout(socket::LIMIT, host.gate.drained(sp.as_str()))
        .await
        .unwrap();

    // Arm the gate so every WriteGuard::finish() returns GateClosed (e.g.
    // host lease expired while the commit was in flight).
    let refusal = GateRefusal::GateClosed { current: Some(1) };
    *host.gate.fail_finish.lock().unwrap() = Some(refusal);

    // 1. Over a routed stream: server must NOT send Committed; it must end the
    // stream with HostMsg::Refused(refusal).
    let mut routed = Route::open(&connection, 1, 10, 1).await;
    routed
        .send(ClientMessage::Event(write_routed.clone()).encode().unwrap())
        .await;
    assert_eq!(routed.next().await, Some(HostMsg::Refused(refusal)));

    // 1b. Review nonce over a routed stream when finish() fails: must NOT send
    // Nonce; must end the stream with HostMsg::Refused(refusal).
    let mut routed_review = Route::open(&connection, 1, 10, 1).await;
    let review_req = Review {
        space_id: target.0,
        request_id: 51,
        verb_id: SpaceVerb::Delete(target.0).id() as u32,
    }
    .encode()
    .unwrap();
    routed_review.send(review_req.clone()).await;
    assert_eq!(routed_review.next().await, Some(HostMsg::Refused(refusal)));

    // 1c. Outcome query over a routed stream when finish() fails: must NOT
    // send Settled; must end the stream with HostMsg::Refused(refusal).
    let mut routed_outcome = Route::open(&connection, 1, 10, 1).await;
    let outcome_req = OutcomeQuery {
        request_id: 52,
        space_id: target.0,
        target: write_routed.outcome_target().unwrap(),
        client_event_id: write_routed.client_event_id.clone().try_into().unwrap(),
    }
    .encode()
    .unwrap();
    routed_outcome.send(outcome_req).await;
    assert_eq!(routed_outcome.next().await, Some(HostMsg::Refused(refusal)));

    // 1d. Subscribe over a routed stream when finish() fails: must NOT send
    // First; must end the stream with HostMsg::Refused(refusal).
    let mut routed_sub = Route::open(&connection, 1, 10, 1).await;
    routed_sub.send(subscription(target, 3)).await;
    assert_eq!(routed_sub.next().await, Some(HostMsg::Refused(refusal)));

    // 2. Over a direct /ws session: server must NOT send Committed; it must
    // answer Outcome::Busy.
    let (mut local, token) =
        socket::open_kind(format!("ws://{}/ws", host.http), 1, ClientKind::Row).await;
    let frame = invoke(&mut local, &write_local).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Busy { .. }),
        "expected Busy when WriteGuard::finish fails, got: {frame:?}"
    );

    // 2b. HTTP /api/upload when finish() fails: must NOT return 200 OK; must
    // answer 503 Service Unavailable.
    let mut http_stream = TcpStream::connect(host.http).await.unwrap();
    let body = b"hello";
    let http_req = format!(
        "POST /api/upload HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nx-cf-space: {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        host.http,
        socket::hex(&token),
        socket::hex(&target.0),
        body.len(),
    );
    http_stream.write_all(http_req.as_bytes()).await.unwrap();
    http_stream.write_all(body).await.unwrap();
    let mut http_reply = vec![];
    timeout(socket::LIMIT, http_stream.read_to_end(&mut http_reply))
        .await
        .unwrap()
        .unwrap();
    assert!(
        http_reply.starts_with(b"HTTP/1.1 503"),
        "expected 503 when WriteGuard::finish fails on upload, got: {}",
        String::from_utf8_lossy(&http_reply)
    );

    // 2c. Direct /ws Review nonce and Subscribe when finish() fails: must NOT
    // send Nonce or First; must answer Refusal.
    let review_reply = local.exchange(review_req).await;
    assert!(
        Nonce::decode(&review_reply).is_none(),
        "must not issue review Nonce when finish() fails"
    );
    let sub_reply = local.exchange(subscription(target, 3)).await;
    assert!(
        matches!(
            ServerMessage::decode(&sub_reply),
            Ok(ServerMessage::Refusal(_))
        ),
        "expected Refusal on Subscribe when finish() fails, got: {:?}",
        ServerMessage::decode(&sub_reply)
    );
    drop(local);

    // 3. Space creation over direct /ws when finish() fails: must NOT send
    // CreateResult::Created; must answer CreateResult::Busy.
    let sp2 = space(11);
    host.gate.open(sp2.as_str(), 1);
    let (mut local, _) =
        socket::open_kind(format!("ws://{}/ws", host.http), 1, ClientKind::Row).await;
    let mut genesis = commonfabric_core_abi::space::Genesis {
        space_id: id(11),
        first_owner: id(1),
        created_at_ms: now(),
        root: None,
        signature: vec![],
        space_key: vec![],
    };
    genesis.sign(&key(11)).unwrap();
    let req = commonfabric_core_abi::space::Create {
        request_id: 99,
        genesis,
    }
    .encode()
    .unwrap();
    local.send(Message::Binary(req.into())).await.unwrap();
    let reply = match timeout(socket::LIMIT, local.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
    {
        Message::Binary(bytes) => commonfabric_core_abi::space::Created::decode(&bytes).unwrap(),
        other => panic!("unexpected ws message: {other:?}"),
    };
    assert!(
        matches!(
            reply.result,
            commonfabric_core_abi::space::CreateResult::Busy { .. }
        ),
        "expected CreateResult::Busy when WriteGuard::finish fails, got: {:?}",
        reply.result
    );
    drop(local);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn evicted_spaces_credit_per_creator_quota_over_host_lifetime() {
    // Limit creator 1 to 2 live spaces at a time, then create 4 over the
    // host's lifetime as spaces are evicted/moved off.
    let host = Host::serve_with(tempfile::tempdir().unwrap(), false, 2).await;
    host.serving().await;
    host.spaces.attached().await;
    let (_endpoint, connection) = host.router().await;

    for n in [10u8, 11, 12, 13] {
        host.gate.open(space(n).as_str(), 1);
    }
    // Create spaces 10 and 11 (reaches limit 2).
    let mut r10 = Route::open(&connection, 1, 10, 1).await;
    let _ = created(&mut r10, 10).await;
    let mut r11 = Route::open(&connection, 1, 11, 1).await;
    let _ = created(&mut r11, 11).await;

    // While 10 and 11 are still hosted, creating 12 is refused.
    let mut r12 = Route::open(&connection, 1, 12, 1).await;
    let mut g12 = commonfabric_core_abi::space::Genesis {
        space_id: id(12),
        first_owner: id(1),
        created_at_ms: now(),
        root: None,
        signature: vec![],
        space_key: vec![],
    };
    g12.sign(&key(12)).unwrap();
    let req12 = commonfabric_core_abi::space::Create {
        request_id: 1,
        genesis: g12,
    }
    .encode()
    .unwrap();
    let reply = commonfabric_core_abi::space::Created::decode(&r12.exchange(req12).await).unwrap();
    assert!(matches!(
        reply.result,
        commonfabric_core_abi::space::CreateResult::Refused
    ));
    drop(r10);
    drop(r11);
    drop(r12);

    // Evict spaces 10 and 11 (simulating moving them off this host).
    for n in [10u8, 11] {
        host.gate.seal(space(n).as_str());
        host.spaces.evict_space(space(n).as_str()).await.unwrap();
    }

    // Now the host can create spaces 12 and 13 (> limit 2 over its lifetime).
    let mut r12 = Route::open(&connection, 1, 12, 1).await;
    let _ = created(&mut r12, 12).await;
    let mut r13 = Route::open(&connection, 1, 13, 1).await;
    let _ = created(&mut r13, 13).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn evict_return_delete_cannot_double_credit_per_creator_quota() {
    // Regression test for F5 / P1-4: evicting a space, letting it return
    // (re-open via `mark_open`), and then deleting it must NOT double-credit
    // the creator and allow 3 live spaces against a limit of 2.
    let host = Host::serve_with(tempfile::tempdir().unwrap(), false, 2).await;
    host.serving().await;
    host.spaces.attached().await;
    let (_endpoint, connection) = host.router().await;

    for n in [10u8, 11, 12, 13] {
        host.gate.open(space(n).as_str(), 1);
    }
    let mut r10 = Route::open(&connection, 1, 10, 1).await;
    let target10 = (id(10), created(&mut r10, 10).await);
    let mut r11 = Route::open(&connection, 1, 11, 1).await;
    let _ = created(&mut r11, 11).await;
    drop(r10);
    drop(r11);

    // Evict space 10 (credits creator once -> 1 live).
    host.gate.seal(space(10).as_str());
    host.spaces.evict_space(space(10).as_str()).await.unwrap();

    // Space 10 returns to this host and re-opens (`mark_open` re-charges -> 2 live).
    host.gate.open(space(10).as_str(), 2);
    let mut r10_back = Route::open(&connection, 1, 10, 2).await;
    commit(&mut r10_back, target10, 1, grant(3)).await;

    // With 10 and 11 both live, creating 12 must be refused.
    let mut r12 = Route::open(&connection, 1, 12, 1).await;
    let reply = Created::decode(&r12.exchange(create(12)).await).unwrap();
    assert!(matches!(reply.result, CreateResult::Refused));
    drop(r12);

    // Delete space 10 (credits once -> 1 live, NOT 0).
    commit(&mut r10_back, target10, 2, SpaceVerb::Delete(id(10))).await;
    drop(r10_back);

    // Creating 12 succeeds (reaches limit 2: spaces 11 and 12 live).
    let mut r12 = Route::open(&connection, 1, 12, 1).await;
    let _ = created(&mut r12, 12).await;
    drop(r12);

    // Creating 13 MUST be refused — cannot hold 3 live spaces under limit 2.
    let mut r13 = Route::open(&connection, 1, 13, 1).await;
    let reply = Created::decode(&r13.exchange(create(13)).await).unwrap();
    assert!(
        matches!(reply.result, CreateResult::Refused),
        "double-credit allowed a 3rd live space under limit 2: {:?}",
        reply.result
    );
    drop(r13);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unmount_credits_per_creator_quota() {
    // Limit creator 1 to 1 live space. Mount space 10 at its own root, create
    // it, evict and unmount it, then verify creator 1 can create space 11.
    let host = Host::serve_with(tempfile::tempdir().unwrap(), false, 1).await;
    host.serving().await;
    host.spaces.attached().await;
    let mounts = tempfile::tempdir().unwrap();
    let mount10 = mounts.path().join("space10");
    fs::create_dir_all(&mount10).unwrap();
    host.spaces
        .mount_space(space(10).as_str(), mount10)
        .await
        .unwrap();
    host.gate.open(space(10).as_str(), 1);
    host.gate.open(space(11).as_str(), 1);

    let (_endpoint, connection) = host.router().await;
    let mut r10 = Route::open(&connection, 1, 10, 1).await;
    let _ = created(&mut r10, 10).await;
    drop(r10);

    // Limit 1 reached: creating 11 is refused while 10 is mounted.
    let mut r11 = Route::open(&connection, 1, 11, 1).await;
    let reply = Created::decode(&r11.exchange(create(11)).await).unwrap();
    assert!(matches!(reply.result, CreateResult::Refused));
    drop(r11);

    host.gate.seal(space(10).as_str());
    host.spaces.evict_space(space(10).as_str()).await.unwrap();
    host.spaces.unmount_space(space(10).as_str()).await.unwrap();

    // After unmount, creator 1 can create space 11.
    let mut r11 = Route::open(&connection, 1, 11, 1).await;
    let _ = created(&mut r11, 11).await;
    drop(r11);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn require_session_binding_refuses_unsigned_and_records_router_cn() {
    let host = Host::serve_with(tempfile::tempdir().unwrap(), true, 4).await;
    let sp = space(10);
    let sp_forged = space(11);
    host.gate.open(sp.as_str(), 1);
    host.gate.open(sp_forged.as_str(), 1);

    // Connect with a named router CN so we can verify identity recording.
    let router_cert = host.routers.issue(
        "router-east-1.cf",
        rcgen::ExtendedKeyUsagePurpose::ClientAuth,
    );
    let client = host.client(vec![kx_group::SECP384R1MLKEM1024], Some(router_cert));
    let (_endpoint, connection) = host.connect(client).await;
    let connection = connection.unwrap();

    // 1. Unsigned routed stream (binding: None) is refused with stream reset.
    let mut unsigned = Route::open(&connection, 1, 10, 1).await;
    let err = timeout(
        socket::LIMIT,
        interconnect::read_frame(&mut unsigned.recv, MAX_HOST_FRAME),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
    assert!(host.sessions.routed_identities().is_empty());

    // 2. D2 regression: a router that knows only principal 1's public key
    // fabricates a SessionBinding WITHOUT a client ML-DSA-65 proof-of-possession.
    // Attempting Create MUST be refused!
    let forged_binding = SessionBinding {
        slot: 1,
        anchor: [7; 32],
        render_validity_ms: 60_000,
        public_key: Box::new(*key(1).public_key()),
    };
    let mut forged_create = Route::bound(&connection, 1, 11, 1, Some(forged_binding.clone())).await;
    let _ = interconnect::write_frame(&mut forged_create.send, &create(11)).await;
    let err = timeout(
        socket::LIMIT,
        interconnect::read_frame(&mut forged_create.recv, MAX_HOST_FRAME),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");

    // 3. D2 regression: a binding carrying a proof signed by the WRONG key
    // (key(2) forging for principal(1)) MUST also be refused!
    let wrong_proof = forged_binding.sign_proof(&key(2)).unwrap();
    let wrong_header = StreamOpenHeader {
        session_id: [3; 16],
        principal: PrincipalId(id(1)),
        space: sp_forged.clone(),
        target_epoch: 1,
        binding: Some(forged_binding.clone()),
        extensions: BTreeMap::new(),
    }
    .with_binding_proof(wrong_proof);
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    send.write_all(&wrong_header.encode()).await.unwrap();
    let err = timeout(
        socket::LIMIT,
        interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
    assert!(host.sessions.routed_identities().is_empty());

    // 4. Legitimately bound stream with client ML-DSA-65 proof-of-possession
    // is admitted, serves Create & Subscribe, and records router CN.
    let valid_proof = forged_binding.sign_proof(&key(1)).unwrap();
    let header = StreamOpenHeader {
        session_id: [2; 16],
        principal: PrincipalId(id(1)),
        space: sp.clone(),
        target_epoch: 1,
        binding: Some(forged_binding.clone()),
        extensions: BTreeMap::new(),
    }
    .with_binding_proof(valid_proof);
    let (mut send, recv) = connection.open_bi().await.unwrap();
    send.write_all(&header.encode()).await.unwrap();
    let mut bound = Route { send, recv };
    let target = (id(10), created(&mut bound, 10).await);
    let ServerMessage::First(_) =
        ServerMessage::decode(&bound.exchange(subscription(target, 3)).await).unwrap()
    else {
        panic!("Valid bound Subscribe should succeed")
    };
    assert_eq!(
        host.sessions.routed_identities(),
        vec!["router-east-1.cf".to_owned()]
    );

    // 5. D2 regression on Subscribe: a router fabricating a SessionBinding
    // without client proof on the already-created space 10 MUST be refused!
    let mut forged_sub = Route::bound(&connection, 1, 10, 1, Some(forged_binding)).await;
    let _ = interconnect::write_frame(&mut forged_sub.send, &subscription(target, 3)).await;
    let err = timeout(
        socket::LIMIT,
        interconnect::read_frame(&mut forged_sub.recv, MAX_HOST_FRAME),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");

    drop(bound);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p256_router_certificate_is_refused_by_cnsa_verifier() {
    let host = Host::start().await;
    let p256_router = host.routers.issue_p256(
        "weak-router.test",
        rcgen::ExtendedKeyUsagePurpose::ClientAuth,
    );
    let client = host.client(vec![kx_group::SECP384R1MLKEM1024], Some(p256_router));
    // Server's CertificateRequest advertises only CNSA 2.0 Level 5 signature
    // schemes (ECDSA_NISTP384_SHA384 / ML_DSA_87), so a P-256 client cannot
    // present a matching certificate and is refused with CERTIFICATE_REQUIRED.
    refused_handshake(&host, client, CERTIFICATE_REQUIRED).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gated_host_serves_home_reading_plan_for_principal_without_home() {
    // Regression test for C8: a principal who legitimately has NO Home space
    // anywhere runs a plan that reads `WishSource::Home` on a gated host over
    // a routed QUIC stream and receives `First` (not `HostMsg::Refused` / `Busy`).
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_exec::space_instance::SpaceVerbId;

    const HOME_WISH: &str = r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"home","title">}>)=>({
    [UI]: <p>{s.name ?? "missing"}</p>
}));
"#;

    let host = Host::start().await;
    // Open ONLY space 10; principal 1's Home space (`id(1)`) does not exist anywhere.
    host.gate.open(space(10).as_str(), 1);
    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);

    let save = SourceMessage::SavePattern {
        request_id: 2,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Init,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), HOME_WISH.into())].into(),
            lock: None,
        },
    }
    .encode_with(&Options {
        condition: Some(Condition::First),
        ..Default::default()
    })
    .unwrap();
    let reply = route.exchange(save).await;
    let Some(SourceMessage::SavePatternResult {
        result: SaveResult::Accepted { lock, .. },
        ..
    }) = SourceMessage::decode(&reply)
    else {
        panic!("SavePattern failed: {:?}", SourceMessage::decode(&reply));
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let lineage = hex(&lock.lineage);
    let view = lock.views.active["entry#Page.[UI]"];

    let args = commonfabric_core_abi::space::arguments(
        &[
            (1, call::Value::Bytes(lineage)),
            (2, call::Value::Record(Default::default())),
            (3, call::Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let inst_event = EventMessage {
        client_event_id: vec![78; 32],
        space: target.0.to_vec(),
        instance: target.1.to_vec(),
        plan: None,
        handler: SpaceVerbId::Instantiate as u32,
        owning_row: None,
        arguments: args,
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
        created_at_ms: now() as f64,
        statement: vec![],
    };
    let frame = invoke(&mut route, &inst_event).await;
    let Outcome::Committed { allocations } = &frame.outcomes[0].kind else {
        panic!("expected committed instance: {frame:?}");
    };
    let app = (target.0, allocations.as_slice().try_into().unwrap());
    introduce(&mut route, app).await;

    // Subscribe to the Home-reading view: principal 1 has NO Home space anywhere,
    // so the gated host must serve `First` with the fallback rather than refusing.
    let sub_reply = route.exchange(subscription(app, view)).await;
    assert!(
        matches!(
            ServerMessage::decode(&sub_reply),
            Ok(ServerMessage::First(_))
        ),
        "principal without Home space must receive First on gated host, got: {:?}",
        ServerMessage::decode(&sub_reply)
    );
    drop(route);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn require_session_binding_accepts_opn1_open_proof_and_refuses_mismatches() {
    let host = Host::serve_with(tempfile::tempdir().unwrap(), true, 4).await;
    host.serving().await;
    let sp = space(10);
    host.gate.open(sp.as_str(), 1);
    let (_endpoint, connection) = host.router().await;

    let router_did = key(98).did().to_string();
    let authority = host.http.to_string();
    let challenge_nonce = [0x41u8; 16];
    let client_nonce = [0x42u8; 16];
    let client_key = key(1);
    let anchor = commonfabric_core_identity::session_anchor(
        &router_did,
        &challenge_nonce,
        &client_nonce,
        client_key.public_key(),
    );
    let binding = SessionBinding {
        slot: 1,
        anchor,
        render_validity_ms: 60_000,
        public_key: Box::new(*client_key.public_key()),
    };

    let make_opn1 = |signer: &SigningKey, auth: &str| {
        let statement = open_bytes(&challenge_nonce, &router_did, auth);
        let detached = &signer.try_sign_cose(&statement).unwrap();
        SessionBinding::encode_open_proof(
            &router_did,
            auth,
            &challenge_nonce,
            &client_nonce,
            detached,
        )
        .unwrap()
    };

    // 1. Wrong authority in OPN1 proof -> refused with ConnectionReset.
    {
        let wrong_auth_proof = make_opn1(&client_key, "wrong.authority.test");
        let header = StreamOpenHeader {
            session_id: [10; 16],
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(wrong_auth_proof);
        assert!(header.verify_binding_proof());
        assert!(!header.verify_binding_proof_for_authority(&authority));
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let err = timeout(
            socket::LIMIT,
            interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
    }

    // 2. Wrong anchor in binding -> rejected by decode and refused on stream.
    {
        let valid_proof = make_opn1(&client_key, &authority);
        let mut wrong_anchor_binding = binding.clone();
        wrong_anchor_binding.anchor[0] ^= 0xff;
        let header = StreamOpenHeader {
            session_id: [11; 16],
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(wrong_anchor_binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(valid_proof);
        assert!(!header.verify_binding_proof_for_authority(&authority));
        assert_eq!(
            StreamOpenHeader::decode(&header.encode()),
            Err(WireError::Extension)
        );
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let err = timeout(
            socket::LIMIT,
            interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
    }

    // 3. Wrong signing key -> rejected by decode and refused on stream.
    {
        let wrong_key_proof = make_opn1(&key(2), &authority);
        let header = StreamOpenHeader {
            session_id: [12; 16],
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(wrong_key_proof);
        assert!(!header.verify_binding_proof_for_authority(&authority));
        assert_eq!(
            StreamOpenHeader::decode(&header.encode()),
            Err(WireError::Extension)
        );
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let err = timeout(
            socket::LIMIT,
            interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
    }

    // 4. Trailing byte in OPN1 proof -> rejected by decode.
    {
        let mut trailing_proof = make_opn1(&client_key, &authority);
        trailing_proof.push(0);
        let header = StreamOpenHeader {
            session_id: [13; 16],
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(trailing_proof);
        assert_eq!(
            StreamOpenHeader::decode(&header.encode()),
            Err(WireError::Extension)
        );
    }

    // 4b. Unframed `router_did || authority` boundary-shift forgery:
    // client signed for `(router_did, "dev." + authority)`, attacker shifts
    // `"dev."` into `router_did` and sets `authority` to the host's authority
    // so `open_bytes` matches byte-for-byte -> MUST be rejected because
    // `router_did` is not a canonical `MlDsa65Did`.
    {
        let dev_authority = format!("dev.{authority}");
        let statement = open_bytes(&challenge_nonce, &router_did, &dev_authority);
        let detached = &client_key.try_sign_cose(&statement).unwrap();
        let shifted_router_did = format!("{router_did}dev.");
        let shifted_anchor = commonfabric_core_identity::session_anchor(
            &shifted_router_did,
            &challenge_nonce,
            &client_nonce,
            client_key.public_key(),
        );
        let shifted_binding = SessionBinding {
            slot: 1,
            anchor: shifted_anchor,
            render_validity_ms: 60_000,
            public_key: Box::new(*client_key.public_key()),
        };
        let shifted_proof = SessionBinding::encode_open_proof(
            &shifted_router_did,
            &authority,
            &challenge_nonce,
            &client_nonce,
            detached,
        )
        .unwrap();
        let header = StreamOpenHeader {
            session_id: [15; 16],
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(shifted_binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(shifted_proof);
        assert!(!header.verify_binding_proof());
        assert!(!header.verify_binding_proof_for_authority(&authority));
        assert_eq!(
            StreamOpenHeader::decode(&header.encode()),
            Err(WireError::Extension)
        );
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let err = timeout(
            socket::LIMIT,
            interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
    }

    // 5. Valid OPN1 Control::Open proof matching authority and session_anchor
    // is ACCEPTED when require_session_binding = true, serving Create & Subscribe.
    {
        let valid_proof = make_opn1(&client_key, &authority);
        let header = StreamOpenHeader {
            session_id: [14; 16],
            principal: PrincipalId(id(1)),
            space: sp,
            target_epoch: 1,
            binding: Some(binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(valid_proof);
        assert!(header.verify_binding_proof_for_authority(&authority));
        let encoded = header.encode();
        let (decoded, len) = StreamOpenHeader::decode(&encoded).unwrap();
        assert_eq!(len, encoded.len());
        assert_eq!(decoded, header);

        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&encoded).await.unwrap();
        let mut route = Route { send, recv };
        let target = (id(10), created(&mut route, 10).await);
        let ServerMessage::First(_) =
            ServerMessage::decode(&route.exchange(subscription(target, 3)).await).unwrap()
        else {
            panic!("Valid OPN1 bound Subscribe should succeed")
        };
        drop(route);
    }

    host.stop().await;
}

/// Regression test for 1.A6: when a Home-reading plan runs on a host whose gate
/// reports `known_remote(home) == true`, the host must refuse THAT request with
/// a retryable `Busy` refusal WITHOUT tearing down the consumer space's routed
/// QUIC stream so subsequent subscriptions/requests on the same stream succeed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn known_remote_home_refusal_keeps_routed_stream_open() {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_exec::space_instance::SpaceVerbId;

    const HOME_WISH: &str = r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"home","title">}>)=>({
    [UI]: <p>{s.name ?? "missing"}</p>
}));
"#;

    let host = Host::start().await;
    host.gate.open(space(10).as_str(), 1);
    // Principal 1's Home space lives on another host in the cluster.
    host.gate
        .remote
        .lock()
        .unwrap()
        .insert(space(1).as_str().to_owned());

    let (_endpoint, connection) = host.router().await;
    let mut route = Route::open(&connection, 1, 10, 1).await;
    let target = (id(10), created(&mut route, 10).await);

    let save = SourceMessage::SavePattern {
        request_id: 2,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Init,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), HOME_WISH.into())].into(),
            lock: None,
        },
    }
    .encode_with(&Options {
        condition: Some(Condition::First),
        ..Default::default()
    })
    .unwrap();
    let reply = route.exchange(save).await;
    let Some(SourceMessage::SavePatternResult {
        result: SaveResult::Accepted { lock, .. },
        ..
    }) = SourceMessage::decode(&reply)
    else {
        panic!("SavePattern failed: {:?}", SourceMessage::decode(&reply));
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let lineage = hex(&lock.lineage);
    let view = lock.views.active["entry#Page.[UI]"];

    let args = commonfabric_core_abi::space::arguments(
        &[
            (1, call::Value::Bytes(lineage)),
            (2, call::Value::Record(Default::default())),
            (3, call::Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let inst_event = EventMessage {
        client_event_id: vec![79; 32],
        space: target.0.to_vec(),
        instance: target.1.to_vec(),
        plan: None,
        handler: SpaceVerbId::Instantiate as u32,
        owning_row: None,
        arguments: args,
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
        created_at_ms: now() as f64,
        statement: vec![],
    };
    let frame = invoke(&mut route, &inst_event).await;
    let Outcome::Committed { allocations } = &frame.outcomes[0].kind else {
        panic!("expected committed instance: {frame:?}");
    };
    let app = (target.0, allocations.as_slice().try_into().unwrap());
    introduce(&mut route, app).await;

    // 1. Subscribing to the Home-reading view must return a retryable Busy
    // refusal (NOT First with missing-home fallback, and NOT HostMsg::Refused
    // stream teardown).
    let home_sub = route.exchange(subscription(app, view)).await;
    assert!(
        matches!(
            ServerMessage::decode(&home_sub),
            Ok(ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { .. },
                ..
            }))
        ),
        "known-remote Home subscribe must return retryable Busy without closing stream, got: {:?}",
        ServerMessage::decode(&home_sub)
    );

    // 2. The routed stream MUST remain open and serve other requests on space 10.
    let space_sub = route.exchange(subscription(target, 3)).await;
    assert!(
        matches!(
            ServerMessage::decode(&space_sub),
            Ok(ServerMessage::First(_))
        ),
        "routed stream must stay open after known-remote Home refusal, got: {:?}",
        ServerMessage::decode(&space_sub)
    );

    drop(route);
    host.stop().await;
}

/// Regression test for 1.C2: a host configured with explicit `:443` authority
/// accepts an OPN1 proof signed for the matching portless authority (as used by
/// browsers and memory-router at HTTPS default port 443), while still rejecting
/// mismatched ports (`:8443`) and mismatched hostnames.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn require_session_binding_accepts_portless_opn1_authority_against_443_host() {
    let host = Host::serve_with_authority(
        tempfile::tempdir().unwrap(),
        true,
        4,
        Some("router.example.com:443".to_owned()),
    )
    .await;
    host.serving().await;
    let sp = space(10);
    host.gate.open(sp.as_str(), 1);
    let (_endpoint, connection) = host.router().await;

    let router_did = key(98).did().to_string();
    let challenge_nonce = [0x51u8; 16];
    let client_nonce = [0x52u8; 16];
    let client_key = key(1);
    let anchor = commonfabric_core_identity::session_anchor(
        &router_did,
        &challenge_nonce,
        &client_nonce,
        client_key.public_key(),
    );
    let binding = SessionBinding {
        slot: 1,
        anchor,
        render_validity_ms: 60_000,
        public_key: Box::new(*client_key.public_key()),
    };
    let make_opn1 = |auth: &str| {
        let statement = open_bytes(&challenge_nonce, &router_did, auth);
        let detached = &client_key.try_sign_cose(&statement).unwrap();
        SessionBinding::encode_open_proof(
            &router_did,
            auth,
            &challenge_nonce,
            &client_nonce,
            detached,
        )
        .unwrap()
    };

    // 1. Portless authority matches `:443` host -> accepted!
    {
        let header = StreamOpenHeader {
            session_id: [21; 16],
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(make_opn1("router.example.com"));
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let mut route = Route { send, recv };
        let target = (id(10), created(&mut route, 10).await);
        let ServerMessage::First(_) =
            ServerMessage::decode(&route.exchange(subscription(target, 3)).await).unwrap()
        else {
            panic!("Portless OPN1 proof should match :443 host authority")
        };
        drop(route);
    }

    // 2. Non-default port (`:8443`) vs `:443` -> still rejected!
    for (sid, bad_auth) in [
        ([22; 16], "router.example.com:8443"),
        ([23; 16], "other.example.com"),
    ] {
        let header = StreamOpenHeader {
            session_id: sid,
            principal: PrincipalId(id(1)),
            space: sp.clone(),
            target_epoch: 1,
            binding: Some(binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(make_opn1(bad_auth));
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let err = timeout(
            socket::LIMIT,
            interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::ConnectionReset,
            "expected reset for mismatched authority {bad_auth}: {err}"
        );
    }

    host.stop().await;
}

/// The binding of a session that `signer` opened at `auth` through the router
/// whose key is 98, and the proof that the router forwards with it.
fn make_opn1_binding(signer: &SigningKey, auth: &str) -> (SessionBinding, Vec<u8>) {
    let router_did = key(98).did().to_string();
    let challenge_nonce = [0x61u8; 16];
    let client_nonce = [0x62u8; 16];
    let binding = SessionBinding {
        slot: 1,
        anchor: commonfabric_core_identity::session_anchor(
            &router_did,
            &challenge_nonce,
            &client_nonce,
            signer.public_key(),
        ),
        render_validity_ms: 60_000,
        public_key: Box::new(*signer.public_key()),
    };
    let statement = open_bytes(&challenge_nonce, &router_did, auth);
    let proof = SessionBinding::encode_open_proof(
        &router_did,
        auth,
        &challenge_nonce,
        &client_nonce,
        &signer.try_sign_cose(&statement).unwrap(),
    )
    .unwrap();
    (binding, proof)
}

/// Full routed interconnect integration test for browser shell delegated
/// sessions (`EXTENSION_DELEGATION`: `Represents` persona->device chain +
/// `reads_for` grant) and `ClientKind::Engine` (`EXTENSION_CLIENT_KIND`),
/// including rejection of forged, expired, wrong-principal, and malformed
/// extensions.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn routed_browser_shell_delegated_engine_session_and_rejections() {
    use commonfabric_core_server::interconnect::{EXTENSION_CLIENT_KIND, EXTENSION_DELEGATION};
    use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;

    let host = Host::serve_with_creators(
        tempfile::tempdir().unwrap(),
        true,
        4,
        Some("router.example.com:443".to_owned()),
        &[1, 2],
    )
    .await;
    host.serving().await;

    let person_seed = 1u8;
    let persona_seed = 2u8;
    let device_seed = 3u8;
    let sp_seed = 10u8;

    let person_key = key(person_seed);
    let persona_key = key(persona_seed);
    let device_key = key(device_seed);

    // Open gates for person's Home, persona's Home, and target space 10.
    host.gate.open(space(person_seed).as_str(), 1);
    host.gate.open(space(persona_seed).as_str(), 1);
    host.gate.open(space(sp_seed).as_str(), 1);

    let (_endpoint, connection) = host.router().await;

    // Establish Home spaces for Person (1) and Persona (2) so the host's
    // local revocation index is authoritative for both issuers.
    let mut person_home_instance = [0u8; 32];
    for (seed, out_instance) in [
        (person_seed, Some(&mut person_home_instance)),
        (persona_seed, None),
    ] {
        let signer = key(seed);
        let (binding, proof) = make_opn1_binding(&signer, "router.example.com");
        let header = StreamOpenHeader {
            session_id: [seed; 16],
            principal: PrincipalId(id(seed)),
            space: space(seed),
            target_epoch: 1,
            binding: Some(binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(proof);
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let mut route = Route { send, recv };
        let mut genesis = Genesis {
            space_id: id(seed),
            first_owner: id(seed),
            created_at_ms: 7,
            root: None,
            signature: vec![],
            space_key: vec![],
        };
        genesis.sign(&signer).unwrap();
        let reply = route
            .exchange(
                Create {
                    request_id: 1,
                    genesis,
                }
                .encode()
                .unwrap(),
            )
            .await;
        let Some(Created {
            result: CreateResult::Created { space_instance, .. },
            ..
        }) = Created::decode(&reply)
        else {
            panic!("Home creation refused for seed {seed}");
        };
        if let Some(slot) = out_instance {
            *slot = space_instance;
        }
    }

    let now_ms = now();
    let rep = Delegation::issue(
        &persona_key,
        device_key.did().clone(),
        Some(key(98).did().clone()),
        Kind::Represents,
        Scope::ALL,
        now_ms.saturating_sub(1_000),
        Some(now_ms + 3_600_000),
    )
    .unwrap()
    .encode()
    .unwrap();
    let reads_for = ReadDelegation::issue(
        &person_key,
        persona_key.did().clone(),
        Some(key(98).did().clone()),
        ReadsFor,
        Scope {
            spaces: Covered::Only(vec![person_key.did().clone()]),
            role: Ceiling::Reader,
            verbs: Covered::Only(vec![]),
            reads: None,
            further: false,
        },
        now_ms.saturating_sub(1_000),
        Some(now_ms + 3_600_000),
    )
    .unwrap()
    .encode()
    .unwrap();
    let delegation = SessionDelegation {
        chain: vec![rep.clone()],
        scope: None,
        reads_for: Some(reads_for.clone()),
    };
    let engine = ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
    });
    let (device_binding, device_proof) = make_opn1_binding(&device_key, "router.example.com");

    // 1. Valid delegated Persona->Device Engine session creates and subscribes
    //    to space 10 owned by Persona (2), even though Device (3) signed Open.
    {
        let header = StreamOpenHeader {
            session_id: [30; 16],
            principal: PrincipalId(id(persona_seed)),
            space: space(sp_seed),
            target_epoch: 1,
            binding: Some(device_binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(device_proof.clone())
        .with_client_kind(&engine)
        .with_delegation(&delegation)
        .unwrap();

        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        let mut route = Route { send, recv };

        let mut genesis = Genesis {
            space_id: id(sp_seed),
            first_owner: id(persona_seed),
            created_at_ms: 7,
            root: None,
            signature: vec![],
            space_key: vec![],
        };
        genesis.sign(&key(sp_seed)).unwrap();
        let reply = route
            .exchange(
                Create {
                    request_id: 1,
                    genesis,
                }
                .encode()
                .unwrap(),
            )
            .await;
        let Some(Created {
            result: CreateResult::Created { space_instance, .. },
            ..
        }) = Created::decode(&reply)
        else {
            panic!(
                "Delegated Engine Create refused: {:?}",
                Created::decode(&reply)
            );
        };
        let target = (id(sp_seed), space_instance);
        let ServerMessage::First(_) =
            ServerMessage::decode(&route.exchange(subscription(target, 3)).await).unwrap()
        else {
            panic!("Delegated Engine Subscribe on persona-owned space should succeed")
        };
        drop(route);
    }

    // 2. Install a simple pattern on Person's Home space; verify that the
    //    delegated Persona->Device Engine session CAN read its view via the
    //    `reads_for` grant (and gets `First`), whereas the SAME delegated
    //    session WITHOUT `reads_for` is refused!
    {
        use commonfabric_core_abi::source::{LockMode, SaveResult, SourceBundle, SourceMessage};
        use commonfabric_core_compiler::PlanLock;
        use commonfabric_core_exec::space_instance::SpaceVerbId;

        const GREETING: &str = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((_s:PatternState<{}>)=>({
    [UI]: <p>{"hello"}</p>
}));
"#;

        let (person_binding, person_proof) = make_opn1_binding(&person_key, "router.example.com");
        let person_anchor = person_binding.anchor;
        let person_slot = person_binding.slot;
        let person_header = StreamOpenHeader {
            session_id: [32; 16],
            principal: PrincipalId(id(person_seed)),
            space: space(person_seed),
            target_epoch: 1,
            binding: Some(person_binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(person_proof);
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&person_header.encode()).await.unwrap();
        let mut owner_route = Route { send, recv };

        let home_target = (id(person_seed), person_home_instance);
        let save_msg = {
            use commonfabric_core_protocol::interaction::{Action, Body, Invocation, Save, Signed};
            let raw = SourceMessage::SavePattern {
                request_id: 2,
                space: home_target.0.to_vec(),
                expected_plan_hash: None,
                lock_mode: LockMode::Init,
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), GREETING.into())].into(),
                    lock: None,
                },
            }
            .encode()
            .unwrap();
            let mut signed = Signed {
                request_id: 2,
                session_slot: person_slot,
                space: person_key.public_key().to_vec(),
                body: Body::Invoke(Invocation {
                    branch: None,
                    client_event_id: vec![79; 32],
                    event_seq: 1,
                    created_at_ms: now(),
                    action: Action::Save(Save {
                        bundle: raw[50..raw.len() - 6].to_vec(),
                        compile_options: vec![1],
                        expected_plan_hash: None,
                        condition: vec![0],
                    }),
                }),
                signature: vec![],
            };
            let payload = signed
                .payload(person_anchor, None, commonfabric_core_identity::sha256)
                .unwrap();
            signed.signature = person_key.try_sign_cose(&payload).unwrap().to_vec();
            signed.encode().unwrap()
        };
        let reply = owner_route.exchange(save_msg).await;
        let Some(SourceMessage::SavePatternResult {
            result: SaveResult::Accepted { lock, .. },
            ..
        }) = SourceMessage::decode(&reply)
        else {
            panic!(
                "SavePattern on Person's Home failed: {:?}",
                SourceMessage::decode(&reply)
            );
        };
        let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
        let lineage = hex(&lock.lineage);
        let view = lock.views.active["entry#Page.[UI]"];

        let args = commonfabric_core_abi::space::arguments(
            &[
                (1, call::Value::Bytes(lineage)),
                (2, call::Value::Record(Default::default())),
                (3, call::Value::Bool(false)),
            ]
            .into(),
        )
        .unwrap();
        let space_plan_hash = Described::decode(
            &owner_route
                .exchange(
                    Describe {
                        request_id: 20,
                        space: home_target.0,
                        instance: home_target.1,
                    }
                    .encode()
                    .unwrap(),
                )
                .await,
        )
        .unwrap()
        .plan_hash
        .0;
        let inst_msg = {
            use commonfabric_core_protocol::interaction::{
                Action, Authority, Body, Event, Invocation, Signed, Target as Invoked,
            };
            let mut signed = Signed {
                request_id: 3,
                session_slot: person_slot,
                space: person_key.public_key().to_vec(),
                body: Body::Invoke(Invocation {
                    branch: None,
                    client_event_id: vec![80; 32],
                    event_seq: 2,
                    created_at_ms: now(),
                    action: Action::Event(Box::new(Event {
                        target: Invoked {
                            instance: home_target.1,
                            handler: SpaceVerbId::Instantiate as u32,
                            owning_row: None,
                        },
                        plan_hash: space_plan_hash,
                        after_burst_id: None,
                        sealed_burst: None,
                        arguments: args,
                        dependencies: vec![],
                        session_scope_values: vec![],
                        authority: Authority::Ordinary,
                        statement: vec![],
                    })),
                }),
                signature: vec![],
            };
            let payload = signed
                .payload(person_anchor, None, commonfabric_core_identity::sha256)
                .unwrap();
            signed.signature = person_key.try_sign_cose(&payload).unwrap().to_vec();
            signed.encode().unwrap()
        };
        let frame = FrameMessage::decode_batch(&owner_route.exchange(inst_msg).await)
            .unwrap()
            .0;
        let Outcome::Committed { allocations } = &frame.outcomes[0].kind else {
            panic!("expected committed instance on Person's Home: {frame:?}");
        };
        let app = (home_target.0, allocations.as_slice().try_into().unwrap());
        drop(owner_route);

        // 2a. With `reads_for` + `ClientKind::Engine`: Subscribe succeeds and
        //     delivers the compiled plan for the Engine client!
        let header_with_reads_for = StreamOpenHeader {
            session_id: [31; 16],
            principal: PrincipalId(id(persona_seed)),
            space: space(person_seed),
            target_epoch: 1,
            binding: Some(device_binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(device_proof.clone())
        .with_client_kind(&engine)
        .with_delegation(&delegation)
        .unwrap();

        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header_with_reads_for.encode())
            .await
            .unwrap();
        let mut route = Route { send, recv };
        let reply = route.exchange(subscription(app, view)).await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
            panic!(
                "Delegated Engine Subscribe on Person's Home via reads_for should succeed, got: {:?}",
                ServerMessage::decode(&reply)
            );
        };
        assert!(
            !first.dictionaries.plans.is_empty(),
            "ClientKind::Engine routed session should receive plan delivery"
        );
        drop(route);

        // 2b. Without `reads_for`: Subscribe on Person's Home is refused!
        let header_without_reads_for = StreamOpenHeader {
            session_id: [33; 16],
            principal: PrincipalId(id(persona_seed)),
            space: space(person_seed),
            target_epoch: 1,
            binding: Some(device_binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(device_proof.clone())
        .with_client_kind(&engine)
        .with_delegation(&SessionDelegation {
            chain: vec![rep.clone()],
            scope: None,
            reads_for: None,
        })
        .unwrap();
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(&header_without_reads_for.encode())
            .await
            .unwrap();
        let mut no_read_route = Route { send, recv };
        let denied = no_read_route.exchange(subscription(app, view)).await;
        assert!(
            matches!(
                ServerMessage::decode(&denied),
                Ok(ServerMessage::Refusal(_))
            ),
            "Persona without reads_for must be refused on Person's Home, got: {:?}",
            ServerMessage::decode(&denied)
        );
        drop(no_read_route);
    }

    // 3. Negative cases over real QUIC streams: forged, expired, wrong-principal,
    //    truncated EXTENSION_DELEGATION, and malformed EXTENSION_CLIENT_KIND
    //    must ALL reset the stream (never fall back to direct/Row).
    let mut forged_rep = rep.clone();
    *forged_rep.last_mut().unwrap() ^= 1;
    let expired_rep = Delegation::issue(
        &persona_key,
        device_key.did().clone(),
        Some(key(98).did().clone()),
        Kind::Represents,
        Scope::ALL,
        now_ms.saturating_sub(10_000),
        Some(now_ms.saturating_sub(1_000)),
    )
    .unwrap()
    .encode()
    .unwrap();

    let bad_headers = [
        // Forged delegation signature
        StreamOpenHeader {
            session_id: [40; 16],
            principal: PrincipalId(id(persona_seed)),
            space: space(sp_seed),
            target_epoch: 1,
            binding: Some(device_binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(device_proof.clone())
        .with_client_kind(&engine)
        .with_delegation(&SessionDelegation {
            chain: vec![forged_rep],
            scope: None,
            reads_for: None,
        })
        .unwrap(),
        // Expired delegation
        StreamOpenHeader {
            session_id: [41; 16],
            principal: PrincipalId(id(persona_seed)),
            space: space(sp_seed),
            target_epoch: 1,
            binding: Some(device_binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(device_proof.clone())
        .with_client_kind(&engine)
        .with_delegation(&SessionDelegation {
            chain: vec![expired_rep],
            scope: None,
            reads_for: None,
        })
        .unwrap(),
        // Wrong header.principal (claims person_seed instead of persona_seed)
        StreamOpenHeader {
            session_id: [42; 16],
            principal: PrincipalId(id(person_seed)),
            space: space(sp_seed),
            target_epoch: 1,
            binding: Some(device_binding.clone()),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(device_proof.clone())
        .with_client_kind(&engine)
        .with_delegation(&delegation)
        .unwrap(),
        // Truncated EXTENSION_DELEGATION on an otherwise valid direct header
        {
            let (persona_binding, persona_proof) =
                make_opn1_binding(&persona_key, "router.example.com");
            let mut h = StreamOpenHeader {
                session_id: [43; 16],
                principal: PrincipalId(id(persona_seed)),
                space: space(sp_seed),
                target_epoch: 1,
                binding: Some(persona_binding),
                extensions: BTreeMap::new(),
            }
            .with_binding_proof(persona_proof);
            h.extensions.insert(EXTENSION_DELEGATION, vec![1, 0, 0]);
            h
        },
        // Malformed EXTENSION_CLIENT_KIND (invalid kind tag 2)
        {
            let (persona_binding, persona_proof) =
                make_opn1_binding(&persona_key, "router.example.com");
            let mut h = StreamOpenHeader {
                session_id: [44; 16],
                principal: PrincipalId(id(persona_seed)),
                space: space(sp_seed),
                target_epoch: 1,
                binding: Some(persona_binding),
                extensions: BTreeMap::new(),
            }
            .with_binding_proof(persona_proof);
            h.extensions
                .insert(EXTENSION_CLIENT_KIND, vec![2, 0, 0, 0, 0, 0, 0, 0, 0]);
            h
        },
    ];

    for (idx, bad) in bad_headers.iter().enumerate() {
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&bad.encode()).await.unwrap();
        let err = timeout(
            socket::LIMIT,
            interconnect::read_frame(&mut recv, MAX_HOST_FRAME),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::ConnectionReset,
            "bad header #{idx} must reset stream, got: {err}"
        );
    }

    host.stop().await;
}

/// Revocation records that a test can add to and make unavailable.
#[derive(Default)]
struct Records {
    targets: std::sync::Mutex<Vec<(MlDsa65Did, Revoked)>>,
    unavailable: AtomicBool,
}

impl Revocations for Records {
    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        if self.unavailable.load(Ordering::SeqCst) {
            return None;
        }
        let revoked = [Revoked::Id(id), Revoked::Delegate(delegate.clone())];
        let targets = self.targets.lock().unwrap();
        Some(
            targets
                .iter()
                .any(|(by, target)| by == issuer && revoked.contains(target)),
        )
    }

    fn record(&self, issuer: &MlDsa65Did, target: &Revoked) -> HostResult<()> {
        let record = (issuer.clone(), target.clone());
        self.targets.lock().unwrap().push(record);
        Ok(())
    }
}

/// A host whose revocations a test controls, and what a router sends it for
/// device 3, which represents persona 2 and reads for person 1.
struct Delegated {
    host: Host,
    records: Arc<Records>,
    link: Delegation,
    grant: ReadDelegation,
    _endpoint: quinn::Endpoint,
    connection: quinn::Connection,
}

impl Delegated {
    const AUTHORITY: &str = "router.example.com:443";

    async fn start() -> Self {
        let records = Arc::new(Records::default());
        let config = SessionConfig {
            authority: Some(Self::AUTHORITY.to_owned()),
            delegations: Some(Policy {
                represents_ms: 3_600_000,
                acts_for_ms: 3_600_000,
                reads_for_ms: 3_600_000,
                revocations: records.clone(),
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let host = Host::serve_with_config(dir, true, 4, config, &[2]).await;
        host.serving().await;
        host.gate.open(space(10).as_str(), 1);
        let (_endpoint, connection) = host.router().await;
        let start = now() - 1_000;
        let server = key(98).did().clone();
        let link = Delegation::issue(
            &key(2),
            key(3).did().clone(),
            Some(server.clone()),
            Kind::Represents,
            Scope::ALL,
            start,
            Some(start + 3_600_000),
        )
        .unwrap();
        let grant = ReadDelegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(server),
            ReadsFor,
            Scope {
                spaces: Covered::Only(vec![key(1).did().clone()]),
                role: Ceiling::Reader,
                verbs: Covered::Only(vec![]),
                reads: None,
                further: false,
            },
            start,
            Some(start + 3_600_000),
        )
        .unwrap();
        Self {
            host,
            records,
            link,
            grant,
            _endpoint,
            connection,
        }
    }

    /// Opens a stream of the device's session for space 10.
    async fn open(&self, kind: &ClientKind) -> Route {
        let (binding, proof) = make_opn1_binding(&key(3), Self::AUTHORITY);
        let header = StreamOpenHeader {
            session_id: [30; 16],
            principal: PrincipalId(id(2)),
            space: space(10),
            target_epoch: 1,
            binding: Some(binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(proof)
        .with_client_kind(kind)
        .with_delegation(&SessionDelegation {
            chain: vec![self.link.encode().unwrap()],
            scope: None,
            reads_for: Some(self.grant.encode().unwrap()),
        })
        .unwrap();
        let (mut send, recv) = self.connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        Route { send, recv }
    }

    /// Opens a stream that the host has answered, so its session is live.
    async fn live(&self) -> Route {
        let mut route = self.open(&ClientKind::Row).await;
        let reply = route.exchange(create(10)).await;
        assert!(Created::decode(&reply).is_some(), "{reply:?}");
        route
    }
}

/// Asserts that the stream's one remaining frame is `closing(authority)`.
async fn assert_authority_lost(route: &mut Route, case: &str) {
    assert_eq!(
        Control::decode(&route.crab().await),
        Some(Control::Closing {
            reason: Closing::Authority,
            retry_after_ms: None,
        }),
        "{case}"
    );
    assert_eq!(route.next().await, None, "{case}");
}

/// Asserts that the host resets the stream without a frame.
async fn assert_reset(route: &mut Route, case: &str) {
    let error = interconnect::read_frame(&mut route.recv, MAX_HOST_FRAME)
        .await
        .unwrap_err();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::ConnectionReset,
        "{case}: {error}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revocation_on_record_ends_routed_streams_with_closing_authority() {
    type Record = fn(&Delegated) -> (MlDsa65Did, Revoked);
    let cases: [(&str, Record); 3] = [
        ("the delegation", |d| {
            (d.link.issuer.clone(), Revoked::Id(d.link.id))
        }),
        ("the delegate's key", |d| {
            (
                d.link.issuer.clone(),
                Revoked::Delegate(d.link.delegate.clone()),
            )
        }),
        ("the read grant", |d| {
            (d.grant.issuer.clone(), Revoked::Id(d.grant.id))
        }),
    ];
    for (case, revoked) in cases {
        let delegated = Delegated::start().await;
        let mut live = delegated.live().await;

        let (issuer, target) = revoked(&delegated);
        delegated.records.record(&issuer, &target).unwrap();
        delegated.host.sessions.refresh_authority();
        assert_authority_lost(&mut live, case).await;

        let mut refused = delegated.open(&ClientKind::Row).await;
        assert_authority_lost(&mut refused, case).await;
        delegated.host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gate_refusal_gives_way_only_to_a_revocation_on_record() {
    let delegated = Delegated::start().await;
    let gate = &delegated.host.gate;
    let space = space(10);
    let sealed = GateRefusal::GateClosed { current: Some(1) };

    let mut live = delegated.live().await;
    gate.seal(space.as_str());
    assert_eq!(live.refused().await, sealed);
    let mut refused = delegated.open(&ClientKind::Row).await;
    assert_eq!(refused.refused().await, sealed);

    gate.open(space.as_str(), 1);
    let mut live = delegated.live().await;
    let id = Revoked::Id(delegated.link.id);
    delegated
        .records
        .record(&delegated.link.issuer, &id)
        .unwrap();
    // The session's authority is not checked again, so the gate ends it.
    gate.seal(space.as_str());
    assert_authority_lost(&mut live, "open stream").await;
    let mut refused = delegated.open(&ClientKind::Row).await;
    assert_authority_lost(&mut refused, "new stream").await;

    delegated.records.unavailable.store(true, Ordering::SeqCst);
    let mut refused = delegated.open(&ClientKind::Row).await;
    assert_eq!(refused.refused().await, sealed);
    delegated.host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unavailable_revocation_records_leave_a_routed_session_free_to_return() {
    let delegated = Delegated::start().await;
    let mut live = delegated.live().await;

    delegated.records.unavailable.store(true, Ordering::SeqCst);
    delegated.host.sessions.refresh_authority();
    assert_eq!(live.next().await, None);
    let mut refused = delegated.open(&ClientKind::Row).await;
    assert_reset(&mut refused, "unavailable records").await;

    delegated.records.unavailable.store(false, Ordering::SeqCst);
    drop(delegated.live().await);
    delegated.host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_routed_session_that_ends_for_another_reason_gets_no_closing() {
    let delegated = Delegated::start().await;
    // The host runs no engine client of this format.
    let unsupported = ClientKind::Engine(CoreSupport {
        formats: vec![2],
        profiles: vec![],
    });
    let mut refused = delegated.open(&unsupported).await;
    assert_reset(&mut refused, "unsupported engine").await;

    let mut live = delegated.live().await;
    delegated.host.sessions.set_features(Features {
        requires: vec!["unknown".into()],
        ..Default::default()
    });
    assert_eq!(live.next().await, None);
    delegated.host.stop().await;
}

/// Creates space `n` whose root is an instance of `source`. Returns the
/// stream it used, the space's own instance and the root.
async fn installed(connection: &quinn::Connection, n: u8, source: &str) -> (Route, Target, Target) {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_ir::plan::LineageId;

    let lineage = LineageId([n; 32]);
    let mut route = Route::open(connection, 1, n, 1).await;
    let mut genesis = Create::decode(&create(n)).unwrap();
    genesis.genesis.root = Some(lineage);
    genesis.genesis.sign(&key(n)).unwrap();
    let reply = route.exchange(genesis.encode().unwrap()).await;
    let Some(Created {
        result: CreateResult::Created { space_instance, .. },
        ..
    }) = Created::decode(&reply)
    else {
        panic!("Create refused")
    };
    let target = (id(n), space_instance);

    let lineage_text = lineage.0.iter().map(|b| format!("{b:02x}")).collect();
    let save = SourceMessage::SavePattern {
        request_id: 2,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(
                PlanLock::new(lineage_text)
                    .unwrap()
                    .to_json()
                    .unwrap()
                    .into_bytes(),
            ),
        },
    }
    .encode_with(&Options {
        condition: Some(Condition::First),
        ..Default::default()
    })
    .unwrap();
    let saved = SourceMessage::decode(&route.exchange(save).await);
    assert!(
        matches!(
            saved,
            Some(SourceMessage::SavePatternResult {
                result: SaveResult::Accepted { .. },
                ..
            })
        ),
        "{saved:?}"
    );

    let arguments = commonfabric_core_abi::space::arguments(
        &[
            (1, call::Value::Bytes(lineage.0.to_vec())),
            (2, call::Value::Record(Default::default())),
            (3, call::Value::Bool(true)),
        ]
        .into(),
    )
    .unwrap();
    let frame = invoke(
        &mut route,
        &EventMessage {
            space: target.0.to_vec(),
            instance: target.1.to_vec(),
            handler: SpaceVerbId::Instantiate as u32,
            client_event_id: vec![79; 32],
            plan: None,
            created_at_ms: now() as f64,
            arguments,
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        },
    )
    .await;
    let Outcome::Committed { allocations } = &frame.outcomes[0].kind else {
        panic!("expected committed instance: {frame:?}");
    };
    let root = (target.0, allocations.as_slice().try_into().unwrap());
    (route, target, root)
}

/// A person's Home in space 10, whose `addProfile` takes a reference to the
/// profile in space 11, as the browser shell's last step in creating one does.
struct ProfileSpaces {
    host: Host,
    home: Target,
    profile: Target,
}

/// One of a router's client sessions, as its streams' headers state it.
#[derive(Clone, Copy)]
struct ClientSession<'a> {
    router: &'a quinn::Connection,
    session_id: [u8; 16],
    principal: u8,
}

impl ClientSession<'_> {
    async fn open(self, (space_id, _): Target) -> Route {
        let header = StreamOpenHeader {
            session_id: self.session_id,
            principal: PrincipalId(id(self.principal)),
            space: MlDsa65Did::from_digest(space_id),
            target_epoch: 1,
            binding: None,
            extensions: Default::default(),
        };
        let (mut send, recv) = self.router.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        Route { send, recv }
    }
}

impl ProfileSpaces {
    const HOME: &'static str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Profile = {name:string};
type State = {profiles:Default<{target:InstanceRef<Profile>}[], []>};
const addProfile = handler<{target:InstanceRef<Profile>}, State>(
    ({target},s)=>{s.profiles.push({target});});
export const Home = pattern((s:PatternState<State>)=>({
    addProfile:addProfile(s), count:s.profiles.length
}));
"#;
    const PROFILE: &'static str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Profile = pattern((s:PatternState<{name:Default<string,"Ada">}>)=>({name:s.name}));
"#;

    /// Installs both spaces over `router`, and lets principal 2 read the
    /// profile.
    async fn install(host: Host, router: &quinn::Connection) -> Self {
        for n in [10, 11] {
            host.gate.open(space(n).as_str(), 1);
        }
        let (route, _, home) = installed(router, 10, Self::HOME).await;
        route.end().await;
        let (mut route, space, profile) = installed(router, 11, Self::PROFILE).await;
        commit(&mut route, space, 3, grant(2)).await;
        route.end().await;
        Self {
            host,
            home,
            profile,
        }
    }

    /// Looks the profile up on `route`, which must find it.
    async fn look_up(&self, route: &mut Route) {
        let address = format!(
            "cf://{}/{}/cfrow1:{}",
            self.host.http,
            did(&self.profile.0),
            self.profile
                .1
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let request = Resolve {
            request_id: 5,
            address,
        };
        let reply = route.exchange(request.encode().unwrap()).await;
        let result = ResolvedMessage::decode(&reply).unwrap().result;
        assert!(matches!(result, Resolved::Found { .. }), "{result:?}");
    }

    /// Sends Home the profile's reference on `route` as client event `n`.
    async fn add_profile(&self, route: &mut Route, n: u8) -> Outcome {
        let event = self.profile_event(route, n).await;
        invoke(route, &event).await.outcomes.remove(0).kind
    }

    /// Client event `n`, which gives Home the profile's reference.
    async fn profile_event(&self, route: &mut Route, n: u8) -> EventMessage {
        use commonfabric_core_protocol::{
            argument::{Argument, encode_arguments},
            describe::Type,
        };
        let describe = Describe {
            request_id: 3,
            space: self.home.0,
            instance: self.home.1,
        };
        let home = Described::decode(&route.exchange(describe.encode().unwrap()).await).unwrap();
        let verb = home
            .exports
            .iter()
            .find(|e| e.name == "addProfile")
            .unwrap();
        let Some(Type::Record(fields)) = &verb.event else {
            panic!("{verb:?}")
        };
        let target = Argument::ExternalInstance {
            space: self.profile.0,
            instance: self.profile.1,
        };
        EventMessage {
            space: self.home.0.to_vec(),
            instance: self.home.1.to_vec(),
            handler: verb.id,
            client_event_id: vec![n; 32],
            plan: Some(home.plan_hash.0),
            created_at_ms: now() as f64,
            arguments: encode_arguments(&[(fields[0].id, target)].into()).unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        }
    }
}

fn assert_not_found(outcome: &Outcome, case: &str) {
    assert!(
        matches!(outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound),
        "{case}: {outcome:?}"
    );
}

/// A router splits one client session into a stream for each space, so a
/// reference the client received from one space reaches another space on a
/// different stream. The host accepts it there from that session alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reference_crosses_only_between_streams_of_one_routed_session() {
    let host = Host::start().await;
    let (_endpoint, router) = host.router().await;
    // The routers' certificates name them alike, as a fleet's may.
    let (_other_endpoint, other_router) = host.router().await;
    let spaces = ProfileSpaces::install(host, &router).await;

    let client = ClientSession {
        router: &router,
        session_id: [50; 16],
        principal: 1,
    };
    let mut profile = client.open(spaces.profile).await;
    let mut home = client.open(spaces.home).await;
    // Nothing has sent this session the profile yet.
    assert_not_found(&spaces.add_profile(&mut home, 1).await, "before the lookup");
    spaces.look_up(&mut profile).await;

    for (n, case, other) in [
        (
            2,
            "another session of the same person",
            ClientSession {
                session_id: [51; 16],
                ..client
            },
        ),
        (
            3,
            "the same session identifier from another router",
            ClientSession {
                router: &other_router,
                ..client
            },
        ),
    ] {
        let mut home = other.open(spaces.home).await;
        assert_not_found(&spaces.add_profile(&mut home, n).await, case);
    }

    // Another person's stream found the profile under the same identifier.
    let shared_id = [52; 16];
    let mut theirs = ClientSession {
        session_id: shared_id,
        principal: 2,
        ..client
    }
    .open(spaces.profile)
    .await;
    spaces.look_up(&mut theirs).await;
    let mut ours = ClientSession {
        session_id: shared_id,
        ..client
    }
    .open(spaces.home)
    .await;
    assert_not_found(
        &spaces.add_profile(&mut ours, 4).await,
        "another person's session",
    );

    // A zero identifier names no session, so its streams share nothing.
    let unnamed = ClientSession {
        session_id: [0; 16],
        ..client
    };
    let mut unnamed_profile = unnamed.open(spaces.profile).await;
    spaces.look_up(&mut unnamed_profile).await;
    let mut unnamed_home = unnamed.open(spaces.home).await;
    assert_not_found(
        &spaces.add_profile(&mut unnamed_home, 5).await,
        "a zero session identifier",
    );

    let added = spaces.add_profile(&mut home, 6).await;
    assert!(matches!(added, Outcome::Committed { .. }), "{added:?}");
    spaces.host.stop().await;
}

/// A session's references last while it has a stream open, and a later
/// session that reuses its identifier starts with none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_routed_sessions_references_end_with_its_last_stream() {
    let host = Host::start().await;
    let (_endpoint, router) = host.router().await;
    let spaces = ProfileSpaces::install(host, &router).await;
    let client = ClientSession {
        router: &router,
        session_id: [60; 16],
        principal: 1,
    };

    let mut home = client.open(spaces.home).await;
    let mut profile = client.open(spaces.profile).await;
    spaces.look_up(&mut profile).await;
    profile.end().await;
    let added = spaces.add_profile(&mut home, 1).await;
    assert!(matches!(added, Outcome::Committed { .. }), "{added:?}");

    home.end().await;
    let mut home = client.open(spaces.home).await;
    assert_not_found(
        &spaces.add_profile(&mut home, 2).await,
        "a reused session identifier",
    );
    spaces.host.stop().await;
}

/// A session ends with its last stream when the host ends that stream. A
/// session with another stream open keeps its references.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_routed_session_ends_when_the_host_ends_its_last_stream() {
    let host = Host::start().await;
    let (_endpoint, router) = host.router().await;
    let spaces = ProfileSpaces::install(host, &router).await;
    let [open, ended] = [80, 81].map(|n| ClientSession {
        router: &router,
        session_id: [n; 16],
        principal: 1,
    });

    let mut open_home = open.open(spaces.home).await;
    let mut open_profile = open.open(spaces.profile).await;
    spaces.look_up(&mut open_profile).await;
    let mut ended_profile = ended.open(spaces.profile).await;
    spaces.look_up(&mut ended_profile).await;
    spaces.host.gate.seal(space(11).as_str());
    open_profile.refused().await;
    ended_profile.refused().await;
    // Both sessions can reach the profile's space again.
    spaces.host.gate.open(space(11).as_str(), 2);

    let added = spaces.add_profile(&mut open_home, 1).await;
    assert!(matches!(added, Outcome::Committed { .. }), "{added:?}");
    let mut ended_home = ended.open(spaces.home).await;
    assert_not_found(
        &spaces.add_profile(&mut ended_home, 2).await,
        "a session whose last stream the host ended",
    );
    spaces.host.stop().await;
}

/// An event that waits when its session's last stream ends still runs with the
/// session's references, and shares none of them with a later session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_event_does_not_keep_its_routed_session_open() {
    let host = Host::start().await;
    let (_endpoint, router) = host.router().await;
    let spaces = ProfileSpaces::install(host, &router).await;
    let host = &spaces.host;
    host.gate.open(space(12).as_str(), 1);
    let mut setup = Route::open(&router, 1, 12, 1).await;
    let other = (id(12), created(&mut setup, 12).await);

    // More frames than the host queues for a stream while an event waits. The
    // cases with a backlog come last, because the host admits their events
    // after the case has ended.
    const BACKLOG: usize = 40;
    for (n, reset, backlog) in [
        (1, true, 0),
        (3, false, 0),
        (5, true, BACKLOG),
        (7, false, BACKLOG),
    ] {
        let client = ClientSession {
            router: &router,
            session_id: [70 + n; 16],
            principal: 1,
        };
        let mut home = client.open(spaces.home).await;
        let mut profile = client.open(spaces.profile).await;
        spaces.look_up(&mut profile).await;
        profile.end().await;

        // Another connection holds the database's write lock, so the admitted
        // event waits.
        let event = spaces.profile_event(&mut home, n).await;
        let lock = rusqlite::Connection::open(host.database(10)).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let mut admitted = host.gate.admitted.subscribe();
        let before = *admitted.borrow_and_update();
        home.send(ClientMessage::Event(event.clone()).encode().unwrap())
            .await;
        timeout(socket::LIMIT, admitted.wait_for(|n| *n > before))
            .await
            .unwrap()
            .unwrap();
        for _ in 0..backlog {
            home.send(ClientMessage::Event(event.clone()).encode().unwrap())
                .await;
        }
        // This round trip on another stream gives the host time to read the
        // backlog.
        commit(&mut setup, other, n, grant(n + 20)).await;

        // The client resets the stream, or finishes it and stops reading. The
        // host answers either with a reset.
        let resets = || router.stats().frame_rx.reset_stream;
        let before = resets();
        if reset {
            home.send.reset(quinn::VarInt::from_u32(1)).unwrap();
        } else {
            drop(home);
        }
        timeout(socket::LIMIT, async {
            while resets() == before {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        // A later session opens while the event waits.
        let mut later = client.open(other).await;
        commit(&mut later, other, n + 1, grant(n + 21)).await;
        lock.execute_batch("ROLLBACK").unwrap();
        drop(lock);
        let mut home = client.open(spaces.home).await;
        assert_not_found(
            &spaces.add_profile(&mut home, n + 1).await,
            "a session that opened while an event waited",
        );
        let settled = timeout(socket::LIMIT, settled(&mut home, spaces.home, &event))
            .await
            .unwrap();
        assert!(
            matches!(
                settled,
                SettledState::Found(call::Outcome {
                    disposition: Disposition::Committed { .. },
                    ..
                })
            ),
            "{settled:?}"
        );
        later.end().await;
        home.end().await;
    }
    spaces.host.stop().await;
}
