//! Servers joined by streams in memory, and the sessions
//! that a router brings to them.

use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
};

use commonfabric_core_abi::{
    Core,
    describe::{Describe, Described, Export},
    peer::*,
};
use commonfabric_core_ir::plan::{BOOTSTRAP_EXECUTION_PROFILE, UnavailableReason};
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    describe::Type,
    interaction::{self, Action, Authority, Body, Event, Invocation, Signed},
    payload::{Edit, decode_projection},
    session::{ClientKind, CoreSupport},
};
use commonfabric_core_server::{
    interconnect::{
        self, HostMsg, MAX_HOST_FRAME, SessionBinding, SessionDelegation, StreamOpenHeader,
        read_frame, write_frame,
    },
    peer_protocol::{
        PeerAcceptor, Reader, Writer,
        consumer::{PeerConnector, Route},
    },
    protocol::{
        ClientMessage, Disposition, FrameMessage, Outcome, ReasonClass, RefusalMessage,
        ServerMessage, SubscribeMessage, ViewWindow,
    },
};
use commonfabric_core_store::{events::PrincipalId, schema::Value};
use futures_util::{FutureExt, StreamExt, future::BoxFuture, stream::BoxStream};
use tokio::{sync::watch, time::timeout};

use super::host::{Host, Installed, LIMIT, key, now};

/// The authority of the default deployment.
pub const AUTHORITY: &str = "peers.test";

/// Joins the servers. The test says where each space is, and can hold up the
/// streams.
#[derive(Default)]
pub struct Cluster {
    pub servers: Mutex<BTreeMap<String, PeerAcceptor>>,
    pub routes: Mutex<BTreeMap<[u8; 32], watch::Sender<Route>>>,
    /// While set, no byte passes between the servers in either direction.
    pub held: watch::Sender<bool>,
    /// Each stream's first request.
    pub opened: Mutex<Vec<Open>>,
    /// The watches that the servers asked each other for.
    pub watched: Mutex<Vec<Watch>>,
}

impl Cluster {
    pub fn join(&self, name: &str, host: &Host) {
        let mut servers = self.servers.lock().unwrap();
        servers.insert(name.into(), host.peers.clone());
    }

    pub fn route(&self, space: [u8; 32], route: Route) {
        let mut routes = self.routes.lock().unwrap();
        let sender = routes
            .entry(space)
            .or_insert_with(|| watch::Sender::new(Route::Unknown));
        sender.send_replace(route);
    }

    pub fn serve(&self, space: [u8; 32], server: &str, epoch: u64) {
        let server = server.into();
        self.route(space, Route::Serving { server, epoch });
    }

    pub fn hold(&self, held: bool) {
        self.held.send_replace(held);
    }

    pub fn opened(&self) -> Vec<Open> {
        self.opened.lock().unwrap().clone()
    }
}

/// Passes frames on while the servers are not held apart.
pub async fn relay(
    mut from: impl tokio::io::AsyncRead + Unpin,
    mut to: impl tokio::io::AsyncWrite + Unpin,
    mut held: watch::Receiver<bool>,
    seen: impl Fn(&[u8]),
) {
    while let Ok(Some(frame)) = read_frame(&mut from, interconnect::MAX_FRAME_BYTES).await {
        seen(&frame);
        if held.wait_for(|held| !held).await.is_err() || write_frame(&mut to, &frame).await.is_err()
        {
            return;
        }
    }
}

/// The connector that the consumer holds.
pub struct Peers(pub Arc<Cluster>);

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
            tokio::spawn(relay(answers, replies, cluster.held.subscribe(), |_| ()));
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
                    let watches = |frame: &[u8]| {
                        if let Ok(Framed {
                            message: Request::Watch(watch),
                            ..
                        }) = Framed::decode(frame)
                        {
                            cluster.watched.lock().unwrap().push(watch);
                        }
                    };
                    relay(requests, asks, held, watches).await;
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

impl Host {
    /// A session that a router brings to the space of `installed`.
    pub async fn session(
        &self,
        evidence: &ForwardedSession,
        signer: u8,
        kind: &ClientKind,
        installed: &Installed,
    ) -> Session {
        let binding = evidence.binding.clone();
        let (address, config) = self.router.clone();
        let endpoint = quinn::Endpoint::client(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let connecting = endpoint.connect_with(config, address, "host.test").unwrap();
        let connection = connecting.await.unwrap();
        let mut header = StreamOpenHeader {
            session_id: [signer; 16],
            principal: PrincipalId(evidence.principal),
            space: installed.name().parse().unwrap(),
            target_epoch: 1,
            binding: Some(SessionBinding {
                slot: binding.slot,
                anchor: binding.anchor,
                render_validity_ms: binding.render_validity_ms,
                public_key: Box::new(binding.public_key.as_slice().try_into().unwrap()),
            }),
            extensions: Default::default(),
        }
        .with_binding_proof(evidence.binding_proof.clone())
        .with_client_kind(kind);
        if let Some(delegation) = &evidence.delegation {
            let delegation = SessionDelegation::decode(delegation).unwrap();
            header = header.with_delegation(&delegation).unwrap();
        }
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        send.write_all(&header.encode()).await.unwrap();
        // A session names only instances that the server has told it of.
        let describe = Describe {
            request_id: 3,
            space: installed.space(),
            instance: installed.row(),
        };
        write_frame(&mut send, &describe.encode().unwrap())
            .await
            .unwrap();
        let shape = Described::decode(&received(&mut recv).await).expect("a description");
        Session {
            _endpoint: endpoint,
            _connection: connection,
            send,
            recv,
            signer,
            binding,
            sequence: 0,
            space: installed.space(),
            space_key: self.space_key(installed),
            instance: installed.row(),
            shape,
            ended: None,
        }
    }
}

async fn received(recv: &mut quinn::RecvStream) -> Vec<u8> {
    let frame = timeout(LIMIT, read_frame(recv, MAX_HOST_FRAME)).await;
    let frame = frame.unwrap().unwrap().expect("The session ended");
    match HostMsg::decode(&frame).unwrap() {
        HostMsg::Crab(message) => message,
        other => panic!("{other:?}"),
    }
}

/// One routed session, which acts on one instance.
pub struct Session {
    _endpoint: quinn::Endpoint,
    _connection: quinn::Connection,
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    /// Whose key signs its events.
    signer: u8,
    binding: Binding,
    /// How many events it has signed.
    sequence: u32,
    space: [u8; 32],
    /// The public key of the space, which an event names.
    space_key: Vec<u8>,
    instance: [u8; 32],
    pub shape: Described,
    /// The end of the view, which came with the last frame.
    ended: Option<RefusalMessage>,
}

impl Session {
    /// The export `name` as the server describes it.
    pub fn export(&self, name: &str) -> &Export {
        let mut exports = self.shape.exports.iter();
        let found = exports.find(|export| export.name == name);
        found.unwrap_or_else(|| panic!("No export {name}: {:?}", self.shape))
    }

    /// Sends client event `n`, which calls the verb `verb` with the fields of
    /// `arguments`.
    pub async fn call(&mut self, verb: &str, arguments: Vec<(&str, Argument)>, n: u8) {
        let verb = self.export(verb);
        let fields = match &verb.event {
            Some(Type::Record(fields)) => fields.as_slice(),
            _ => &[],
        };
        let id = |name| {
            let field = fields.iter().find(|field| field.name == name);
            field
                .unwrap_or_else(|| panic!("No field {name}: {verb:?}"))
                .id
        };
        let fields = arguments.into_iter().map(|(name, value)| (id(name), value));
        let fields = fields.collect();
        self.send_event(verb.id, &fields, n).await;
    }

    /// Sends client event `n` to `handler`, with its fields by their number.
    pub async fn send_event(&mut self, handler: u32, fields: &BTreeMap<u32, Argument>, n: u8) {
        let arguments = encode_arguments(fields).unwrap();
        self.sequence += 1;
        let mut signed = Signed {
            request_id: self.sequence,
            session_slot: self.binding.slot,
            space: self.space_key.clone(),
            body: Body::Invoke(Invocation {
                branch: None,
                client_event_id: vec![n; 16],
                event_seq: self.sequence.into(),
                created_at_ms: now(),
                action: Action::Event(Box::new(Event {
                    target: interaction::Target {
                        instance: self.instance,
                        handler,
                        owning_row: None,
                    },
                    plan_hash: self.shape.plan_hash.0,
                    after_burst_id: None,
                    sealed_burst: None,
                    arguments,
                    dependencies: vec![],
                    session_scope_values: vec![],
                    authority: Authority::Ordinary,
                    statement: vec![],
                })),
            }),
            signature: vec![],
        };
        let payload = signed
            .payload(
                self.binding.anchor,
                None,
                commonfabric_core_identity::sha256,
            )
            .unwrap();
        let signature = key(self.signer).try_sign_cose(&payload).unwrap();
        signed.signature = signature.to_vec();
        self.send(signed.encode().unwrap()).await;
    }

    /// Opens the view of the export `name`.
    pub async fn follow(&mut self, name: &str) {
        let view = self.export(name).id;
        self.open(view).await;
    }

    pub async fn open(&mut self, view: u32) {
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 9,
            space: self.space.to_vec(),
            instance: self.instance.to_vec(),
            view,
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
        self.send(subscribe.encode().unwrap()).await;
    }

    pub async fn send(&mut self, message: Vec<u8>) {
        write_frame(&mut self.send, &message).await.unwrap();
    }

    pub async fn receive(&mut self) -> Vec<u8> {
        received(&mut self.recv).await
    }

    /// The next message. A frame can also end the view. The end then comes after
    /// the frame, as a refusal.
    pub async fn next(&mut self) -> ServerMessage {
        if let Some(refusal) = self.ended.take() {
            return ServerMessage::Refusal(refusal);
        }
        let bytes = self.receive().await;
        let message = ServerMessage::decode_positioned(&bytes).unwrap().0;
        if matches!(message, ServerMessage::Frame(_)) {
            self.ended = FrameMessage::decode_batch(&bytes).unwrap().1.pop();
        }
        message
    }

    /// The outcome of the next event that settles.
    pub async fn outcome(&mut self) -> Outcome {
        loop {
            if let ServerMessage::Frame(frame) = self.next().await {
                let mut settled = frame.replies.into_iter().chain(frame.outcomes);
                if let Some(event) = settled.next() {
                    return event.kind;
                }
            }
        }
    }

    pub async fn committed(&mut self) {
        match self.outcome().await {
            Outcome::Committed { .. } => (),
            Outcome::Receipt(receipt)
                if matches!(receipt.disposition, Disposition::Committed { .. }) => {}
            other => panic!("{other:?}"),
        }
    }

    pub async fn rejected(&mut self) -> ReasonClass {
        match self.outcome().await {
            Outcome::Rejected { reason } => reason.class(),
            other => panic!("{other:?}"),
        }
    }

    /// Reads the first rows of the followed view. The one value in them is still
    /// loading.
    pub async fn waits(&mut self) {
        let first = loop {
            match self.next().await {
                ServerMessage::First(first) => break first,
                ServerMessage::Refusal(refusal) => panic!("No view: {:?}", refusal.reason),
                _ => continue,
            }
        };
        let rows = decode_projection(&first.rows, false).unwrap();
        let fields = rows.values().flatten().filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields.values().flatten()),
            _ => None,
        });
        let reasons: Vec<_> = fields.flatten().filter_map(|field| field.reason).collect();
        assert_eq!(reasons, [UnavailableReason::Syncing]);
    }

    /// Reads updates of the followed view until one shows `name`. Returns the
    /// other texts that it showed first.
    pub async fn shows(&mut self, name: &str) -> Vec<String> {
        self.shows_with_labels(name).await.0
    }

    /// Returns the labels delivered with the matching text and the texts
    /// that preceded it.
    pub async fn shows_with_labels(
        &mut self,
        name: &str,
    ) -> (Vec<String>, Vec<commonfabric_core_kernel::Label>) {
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
                            return (before, field.labels.clone());
                        }
                        before.push(text);
                    }
                }
            }
        }
    }
}

/// Paints a delivery for a page with the browser's core.
pub fn paint(core: &mut Core, message: &ServerMessage) -> Vec<u8> {
    let reply = core.deliver(&message.encode().unwrap());
    assert!(reply.starts_with(b"CRAB\x01\0"), "{}", reply.escape_ascii());
    let page = core.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat());
    assert!(page.starts_with(b"CRAB\x01\0"), "{}", page.escape_ascii());
    page
}

/// A client that draws pages.
pub fn browser() -> ClientKind {
    ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
    })
}

/// A page in the browser's core.
#[derive(Default)]
pub struct Page {
    core: Core,
    received: u64,
    /// Everything that it painted.
    painted: Vec<u8>,
}

impl Page {
    /// Paints `message` if it changes the page.
    pub fn receive(&mut self, message: &mut ServerMessage) {
        let seq = self.received + 1;
        match message {
            ServerMessage::First(first) => first.seq = seq,
            ServerMessage::Frame(frame) => frame.seq = seq,
            ServerMessage::Refusal(refusal) => panic!("No page: {:?}", refusal.reason),
            _ => return,
        }
        self.received = seq;
        self.painted.extend(paint(&mut self.core, message));
    }

    /// Paints the first rows of the page.
    pub async fn open(&mut self, session: &mut Session) {
        while self.received == 0 {
            self.receive(&mut session.next().await);
        }
    }

    /// Whether the page has painted `text`.
    pub fn shows(&self, text: &str) -> bool {
        let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.painted.windows(text.len()).any(|part| part == text)
    }

    /// The words that the page has painted, for the message of a failed test.
    pub fn words(&self) -> Vec<String> {
        let mut words = vec![String::new()];
        let mut bytes = self.painted.iter().copied().peekable();
        while let Some(byte) = bytes.next() {
            let word = words.last_mut().unwrap();
            if (b' '..=b'~').contains(&byte) && bytes.next_if_eq(&0).is_some() {
                word.push(byte.into());
            } else if word.len() < 3 {
                word.clear();
            } else {
                words.push(String::new());
            }
        }
        words
    }

    /// Paints updates of the page until one paints `text`.
    pub async fn wait(&mut self, session: &mut Session, text: &str) {
        self.painted.clear();
        let found = timeout(LIMIT, async {
            while !self.shows(text) {
                self.receive(&mut session.next().await);
            }
        });
        let found = found.await;
        assert!(found.is_ok(), "no {text:?} in {:?}", self.words());
    }
}
