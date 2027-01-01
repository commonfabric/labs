// Shared signed-directory socket harness for live protocol tests.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
fn id(n: u8) -> [u8; 32] {
    key(n).did().digest()
}
fn person(n: u8) -> Subject {
    Subject::Principal(PrincipalId(id(n)))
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

fn policy() -> CreationPolicy {
    CreationPolicy {
        creators: [(did(&id(1)), 2)].into(),
        invitation_lifetime_ms: 60_000,
        ..Default::default()
    }
}

struct Server {
    addr: SocketAddr,
    sessions: commonfabric_core_server::lifecycle::Sessions,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
}

impl Server {
    async fn start(dir: &Path, server: u8) -> Self {
        Self::start_with(dir, server, SessionConfig::default()).await
    }
    async fn start_with(dir: &Path, server: u8, config: SessionConfig) -> Self {
        Self::revoked(dir, server, config, vec![]).await
    }

    /// Starts the server with the delegations the person has already revoked.
    async fn revoked(dir: &Path, server: u8, config: SessionConfig, revoked: Vec<Target>) -> Self {
        let mut config = Self::delegations(config);
        config.delegations.as_mut().unwrap().revocations = Arc::new(Records(revoked.into()));
        Self::configured(dir, server, config).await
    }

    fn delegations(config: SessionConfig) -> SessionConfig {
        SessionConfig {
            delegations: Some(Policy {
                represents_ms: 120000,
                reads_for_ms: 120_000,
                acts_for_ms: 60000,
                revocations: Arc::new(Records::default()),
            }),
            ..config
        }
    }

    async fn configured(dir: &Path, server: u8, config: SessionConfig) -> Self {
        Self::with_writer(dir, server, config, None).await
    }

    async fn with_writer(
        dir: &Path,
        server: u8,
        config: SessionConfig,
        force_directory: Option<Arc<std::sync::atomic::AtomicUsize>>,
    ) -> Self {
        let public = dir.join("public");
        fs::create_dir_all(&public).unwrap();
        let auth = Auth::new(key(server), config).unwrap();
        let sessions = auth.sessions();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let shutdown = async {
            let _ = done.await;
        };
        let (path, mut policy) = if dir.join("creation.json").is_file() {
            (
                dir.join("spaces"),
                serde_json::from_slice(&fs::read(dir.join("creation.json")).unwrap()).unwrap(),
            )
        } else {
            (dir.join("directory"), policy())
        };
        policy.force_directory = force_directory;
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            path,
            policy,
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            shutdown,
        ));
        Self {
            addr,
            stop,
            task,
            sessions,
        }
    }
    async fn stop(self) {
        drop(self.sessions);
        self.stop.send(()).unwrap();
        timeout(LIMIT, self.task).await.unwrap().unwrap().unwrap();
    }
    async fn open(&self, n: u8, chain: Vec<Vec<u8>>) -> (Socket, Control) {
        self.scoped(n, chain, None).await
    }
    async fn scoped(
        &self,
        n: u8,
        chain: Vec<Vec<u8>>,
        scope: Option<Vec<u8>>,
    ) -> (Socket, Control) {
        open_at(self.addr, n, chain, scope).await
    }
    /// Opens the session of a program. The server prepares some pages differently for
    /// a browser, for example one with a text editor. A test of what a person sees on
    /// a page opens it with `socket::authenticate_url`.
    async fn connect(&self, n: u8) -> Socket {
        let (socket, control) = self.open(n, vec![]).await;
        assert!(matches!(control, Control::Welcome { .. }));
        socket
    }
}
async fn open_at(
    addr: SocketAddr,
    n: u8,
    chain: Vec<Vec<u8>>,
    scope: Option<Vec<u8>>,
) -> (Socket, Control) {
    open_requiring(addr, n, chain, scope, vec![]).await
}
async fn open_requiring(
    addr: SocketAddr,
    n: u8,
    chain: Vec<Vec<u8>>,
    scope: Option<Vec<u8>>,
    requires: Vec<String>,
) -> (Socket, Control) {
    open_features(addr, n, chain, scope, requires, vec!["base".into()]).await
}
async fn open_features(
    addr: SocketAddr,
    n: u8,
    chain: Vec<Vec<u8>>,
    scope: Option<Vec<u8>>,
    requires: Vec<String>,
    understands: Vec<String>,
) -> (Socket, Control) {
    let (socket, reply, _) = open_with_anchor(addr, n, chain, scope, requires, understands).await;
    (socket, reply)
}
async fn open_with_anchor(
    addr: SocketAddr,
    n: u8,
    chain: Vec<Vec<u8>>,
    scope: Option<Vec<u8>>,
    requires: Vec<String>,
    understands: Vec<String>,
) -> (Socket, Control, [u8; 32]) {
    let kind = ClientKind::Row;
    open_enrolled(addr, n, kind, chain, scope, requires, understands, None).await
}
#[allow(clippy::too_many_arguments)]
async fn open_enrolled(
    addr: SocketAddr,
    n: u8,
    kind: ClientKind,
    chain: Vec<Vec<u8>>,
    scope: Option<Vec<u8>>,
    requires: Vec<String>,
    understands: Vec<String>,
    home: Option<Create>,
) -> (Socket, Control, [u8; 32]) {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut socket = Socket {
        inner,
        instance: [0; 32],
    };
    let Control::Challenge {
        nonce,
        identity,
        offers,
        ..
    } = Control::decode(&receive(&mut socket).await).unwrap()
    else {
        panic!()
    };
    assert!(requires.iter().all(|name| offers.contains(name)));
    let socket::Detached { chain, keys, .. } = socket::detach(&chain, None);
    let open = Control::Open(Open {
        kind,
        understands,
        requires,
        client_nonce: [8; 16],
        keys,
        signing_key: key(n).public_key().to_vec(),
        signature: open_proof(&key(n), &nonce, &identity, &addr.to_string()).unwrap(),
        chain,
        scope,
        client: None,
    });
    let mut bytes = open.encode().unwrap();
    if let Some(home) = home {
        use commonfabric_core_protocol::wire::{Reader, Writer};
        let (kind, mut fields) = Reader::message(&bytes).unwrap();
        let mut writer = Writer::message(kind);
        writer.u32(fields.u32().unwrap() + 1).unwrap();
        writer.bytes(fields.remaining()).unwrap();
        writer.byte(12).unwrap();
        let create = home.encode().unwrap();
        writer.len(create.len()).unwrap();
        writer.bytes(&create).unwrap();
        bytes = writer.finish_fields();
    }
    let reply = exchange(&mut socket, bytes).await;
    let anchor = commonfabric_core_identity::session_anchor(
        &identity,
        &nonce,
        &[8; 16],
        key(n).public_key(),
    );
    (socket, Control::decode(&reply).unwrap(), anchor)
}

async fn receive(s: &mut Socket) -> Vec<u8> {
    timeout(LIMIT, s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data()
        .to_vec()
}
async fn exchange(s: &mut Socket, bytes: Vec<u8>) -> Vec<u8> {
    s.send(Message::Binary(bytes.into())).await.unwrap();
    receive(s).await
}

fn genesis(n: u8, owner: u8, time: u64) -> Create {
    let mut g = Genesis {
        space_id: id(n),
        first_owner: id(owner),
        created_at_ms: time,
        root: None,
        space_key: vec![],
        signature: vec![],
    };
    g.sign(&key(n)).unwrap();
    Create {
        request_id: 1,
        genesis: g,
    }
}

async fn create(s: &mut Socket, m: &Create) -> [u8; 32] {
    let bytes = exchange(s, m.encode().unwrap()).await;
    let Created {
        request_id: 1,
        result:
            CreateResult::Created {
                space_id,
                space_instance,
                ..
            },
        ..
    } = Created::decode(&bytes).unwrap()
    else {
        panic!("Create refused")
    };
    assert_eq!(space_id, m.genesis.space_id);
    space_instance
}

fn subscription(space: [u8; 32], instance: [u8; 32], view: u32) -> Vec<u8> {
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

type Space = ([u8; 32], [u8; 32]);

async fn subscribe(s: &mut Socket, (space, instance): Space, view: u32) -> FirstMessage {
    let result = exchange(s, subscription(space, instance, view)).await;
    let result = ServerMessage::decode(&result).unwrap();
    let ServerMessage::First(m) = result else {
        panic!("Subscription refused: {result:?}")
    };
    assert_eq!(&m.dictionaries.identifiers[4..36], &instance);
    assert_eq!(m.sub_id, view);
    m
}

async fn setup(server: &Server) -> (Socket, Space) {
    let mut s = server.connect(1).await;
    let instance = create(&mut s, &genesis(10, 1, 7)).await;
    (s, (id(10), instance))
}

fn review(space: [u8; 32], verb: SpaceVerbId) -> Vec<u8> {
    Review {
        space_id: space,
        request_id: 5,
        verb_id: verb as u32,
    }
    .encode()
    .unwrap()
}
async fn nonce(s: &mut Socket, space: [u8; 32], verb: SpaceVerbId) -> [u8; 32] {
    let n = Nonce::decode(&exchange(s, review(space, verb)).await).unwrap();
    assert!(n.expires_at_ms >= now());
    n.nonce
}

fn evidence(
    signer: u8,
    space: [u8; 32],
    verb: SpaceVerbId,
    args: &[u8],
    nonce: [u8; 32],
) -> Vec<u8> {
    evidence_on(ReviewSurface::Terminal, signer, space, verb, args, nonce)
}

fn evidence_on(
    surface: ReviewSurface,
    signer: u8,
    space: [u8; 32],
    verb: SpaceVerbId,
    args: &[u8],
    nonce: [u8; 32],
) -> Vec<u8> {
    let payload = space_review_signing_bytes(&core::Review {
        space_id: space,
        verb_id: verb,
        args_digest: content_hash(args),
        nonce,
        gesture_time_ms: now() as i64,
        surface,
    });
    let signature = key(signer).try_sign_cose(&payload).unwrap();
    commonfabric_core_identity::cose::SignedRecord {
        statement: &payload,
        signature: &signature,
        key: key(signer).public_key(),
    }
    .encode()
}

fn event(
    (space, instance): Space,
    n: u8,
    verb: SpaceVerbId,
    arguments: Vec<u8>,
    evidence: Option<Vec<u8>>,
) -> EventMessage {
    EventMessage {
        space: space.to_vec(),
        instance: instance.to_vec(),
        handler: verb as u32,
        client_event_id: vec![n; 32],
        plan: None,
        created_at_ms: now() as f64,
        arguments,
        evidence,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    }
}

async fn signed(
    s: &mut Socket,
    target: Space,
    n: u8,
    verb: SpaceVerb<'_>,
    signer: u8,
) -> EventMessage {
    let proof = if verb == SpaceVerb::Leave {
        None
    } else {
        let challenge = nonce(s, target.0, verb.id()).await;
        Some(evidence(
            signer,
            target.0,
            verb.id(),
            &verb.arguments(),
            challenge,
        ))
    };
    event(target, n, verb.id(), verb.arguments(), proof)
}

async fn invoke(s: &mut Socket, m: EventMessage) -> FrameMessage {
    let mut bytes = exchange(s, ClientMessage::Event(m.clone()).encode().unwrap()).await;
    loop {
        let (frame, _) = FrameMessage::decode_batch(&bytes).unwrap();
        if let Some(outcome) = frame.outcomes.first() {
            assert_eq!(outcome.client_event_id, m.client_event_id);
            return frame;
        }
        // A frame for a view that was read before can come first.
        bytes = receive(s).await;
    }
}
async fn commit(s: &mut Socket, target: Space, n: u8, verb: SpaceVerb<'_>) -> FrameMessage {
    commit_as(s, target, n, verb, 1).await
}
/// The same for a session of the person `signer`.
async fn commit_as(
    s: &mut Socket,
    target: Space,
    n: u8,
    verb: SpaceVerb<'_>,
    signer: u8,
) -> FrameMessage {
    let m = signed(s, target, n, verb, signer).await;
    let f = invoke(s, m).await;
    assert!(
        matches!(f.outcomes[0].kind, Outcome::Committed { .. }),
        "{f:?}"
    );
    f
}
