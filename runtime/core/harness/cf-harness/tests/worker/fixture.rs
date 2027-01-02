//! A signed engine peer with the HarnessRequests record and guards of
//! t_effect_19. Each test controls the release of receipts and deltas.

#[path = "../support/peer_session.rs"]
mod peer_session;

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Stdio},
};

use commonfabric_core_address::{Address, Authority, Entity};
use commonfabric_core_client::now;
use commonfabric_core_identity::{Delegation, Kind, Scope, SigningKey};
use commonfabric_core_ir::plan::{LineageId, Number, PlanHash, Text, WorkCounts};
use commonfabric_core_kernel::{IntegrityAtom, Label};
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments, encode_parameters},
    describe::{Callable, Describe, Described, Export, ExportKind, Field, Type},
    interaction,
    lifecycle::{PROTOCOL, sign_description, welcome_bytes},
    outcome::{self, Disposition, ObservationLabel, Shown, Value as Data},
    outcome_query::{OutcomeQuery, Settled, SettledState},
    payload::{evidence, server},
    protocol::{
        ClientMessage, EventMessage, EventOutcome, FirstMessage, FrameMessage, Outcome,
        ServerMessage, SubscribeMessage, SubscriptionDelta,
    },
    resolve::{self, Resolve, Resolved, ResolvedMessage},
    session::{Control, Limits},
    wire::Writer,
};
use serde_json::json;
use tungstenite::{
    Message, WebSocket,
    handshake::server::{Request, Response},
};

use super::support::World;

pub const CLAIM: u32 = 1;
pub const RENEW: u32 = 2;
pub const RESULT: u32 = 3;
pub const PROGRESS: u32 = 4;
const ANNOUNCE: u32 = 5;
const HOPS: u32 = 6;
pub const PROMPT: &str = "Order two loaves.";
/// The reason that ends a request whose profile may not see its space.
pub const PRIVATE_SPACE: &str = "Your agent did not run. Not everyone can read this space, and \
    your agent's settings admit only what everyone can read. To let it work here, name yourself \
    in the profile's `ceiling`. The command `cf-harness \
    config person` names you.";
const INSTANCE: [u8; 32] = [9; 32];
const SPACE: [u8; 32] = [8; 32];
const PLAN: PlanHash = PlanHash([7; 32]);

fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}
pub fn did(n: u8) -> String {
    key(n).did().to_string()
}

pub struct Pattern {
    listener: TcpListener,
    pub requester: u8,
    pub request_id: Option<u8>,
    pub expired_person: bool,
    pub profile: &'static str,
    pub window: u32,
    /// The person the prompt's label names as its author, if any.
    pub author: Option<u8>,
    pub response: Option<Label>,
    trigger: Option<Label>,
    pub pressed: bool,
    /// The deployment signs the queue's plan as its own request pattern.
    pub connector: bool,
    /// The queue gets another plan after its description was read.
    pub replaced: bool,
    /// The label the server states for the space of the queue.
    pub space: Label,
    pub progress: bool,
    pub history: Vec<(u8, u64)>,
    pub until: u64,
    pub result: Option<String>,
    /// The requester has canceled the request.
    pub canceled: bool,
    /// Whether the queue has the export that states the count of a request
    /// (VIEW-70). An earlier queue has none.
    pub counted: bool,
    pub count: Option<f64>,
    /// A server list names a source and a request without the prompt.
    pub listing: Option<&'static str>,
}

impl Pattern {
    pub fn new() -> Self {
        Self {
            listener: TcpListener::bind("127.0.0.1:0").unwrap(),
            requester: 1,
            request_id: None,
            expired_person: false,
            profile: "main",
            window: 100,
            author: Some(1),
            response: None,
            trigger: None,
            pressed: false,
            connector: true,
            replaced: false,
            space: Label::default(),
            progress: false,
            history: vec![],
            until: 0,
            result: None,
            canceled: false,
            counted: false,
            count: None,
            listing: None,
        }
    }

    // A claimed stock request with a confidential key and a public prompt.
    // Supply the trigger only on the certified fields to exercise the
    // worker independently of the connector's prompt serialization.
    pub fn private_key() -> Self {
        let mut pattern = Self::new();
        pattern.trigger = Some(Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(did(1))]],
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "harness".into(),
                enforcer: None,
            }],
        });
        pattern.history.push((2, now()));
        pattern.until = now() + 30_000;
        pattern
    }

    fn row_id(&self) -> [u8; 32] {
        [self.request_id.unwrap_or(self.requester); 32]
    }

    fn id(&self) -> String {
        hex::encode(self.row_id())
    }

    /// Starts an actual serve process with a private journal and store.
    pub fn start(&self, world: &World, signer: u8, lease: u64) -> Worker {
        let path = world.place.home();
        let link = Delegation::issue(
            &key(1),
            key(signer).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            now() - 1000,
            Some(now() + 600_000),
        )
        .unwrap();
        fs::write(path.join("agent"), [signer; 32]).unwrap();
        fs::write(path.join("link"), link.encode().unwrap()).unwrap();
        let target = Address::new(
            Authority::new(
                "127.0.0.1",
                Some(self.listener.local_addr().unwrap().port()),
            )
            .unwrap(),
            Some(did(1)),
            Some(if self.listing.is_some() {
                Entity::Root
            } else {
                Entity::Row(INSTANCE)
            }),
            vec![],
        )
        .unwrap();
        let queue = json!({
            "profile":self.profile,"home":self.listing.is_some(),"lease_ms":lease,"progress_ms":1500,
            "fabric":{"target":target.to_string(),"identity":path.join("agent"),"delegation":[path.join("link")],
                    "deployment":did(99),"journal":path.join("journal")}});
        let mut queues = vec![queue.clone()];
        if self.expired_person {
            let expired = Delegation::issue(
                &key(4),
                key(signer).did().clone(),
                Some(key(99).did().clone()),
                Kind::ActsFor,
                Scope::ALL,
                now() - 60_000,
                Some(now() - 1_000),
            )
            .unwrap();
            fs::write(path.join("expired"), expired.encode().unwrap()).unwrap();
            let mut other = queue;
            other["fabric"]["delegation"] = json!([path.join("expired")]);
            queues.push(other);
        }
        world.configure(&json!({"requests":queues}));
        let child = world
            .command("serve")
            .args(["--requests", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (ws, elevated, anchor) = self.open(signer);
        let mut worker = Worker {
            child,
            ws,
            subscription: None,
            signer,
            lease,
            elevated,
            anchor,
            seq: 0,
            sub: 0,
            counted: self.counted,
            space: self.space.clone(),
            replaced: self.replaced,
            resolved: 0,
        };
        worker.subscribe(self);
        if self.trigger.is_some() || !self.space.confidentiality.is_empty() {
            // Keep the subscription alive while the worker uses its
            // response-bound session for the result.
            let (ws, elevated, anchor) = self.open(signer);
            worker.anchor = anchor;
            assert!(elevated);
            worker.subscription = Some(std::mem::replace(&mut worker.ws, ws));
            worker.seq = 0;
        }
        worker
    }

    /// Encodes the nested record, including the optional signing key and
    /// each claim's time. An optional final flag requests progress.
    fn projection(&self, delta: bool) -> Vec<u8> {
        let principal = |n| Data::Opaque(Text::from(did(n).as_str()).index_key().to_vec());
        let seconds = |n: u64| Data::number(n as f64 / 1000.0);
        let history = self
            .history
            .iter()
            .map(|&(n, at)| Some(Data::Record([(0, seconds(at)), (1, principal(n))].into())))
            .collect();
        let status = if self.canceled {
            "canceled"
        } else if self.result.is_some() {
            "completed"
        } else if self.history.is_empty() {
            "pending"
        } else {
            "claimed"
        };
        let mut fields = std::collections::BTreeMap::from([
            (1, Data::Array(history)),
            (2, seconds(self.history.last().map_or(0, |x| x.1))),
            (3, seconds(self.until)),
            (4, Data::text(&PROMPT.into())),
            (5, Data::text(&self.id().as_str().into())),
            (6, principal(self.requester)),
            (7, Data::text(&self.result.as_deref().unwrap_or("").into())),
            (8, Data::text(&status.into())),
        ]);
        if let Some((n, _)) = self.history.last() {
            fields.insert(0, principal(*n));
        }
        if self.progress {
            fields.insert(9, Data::Bool(true));
        }
        if self.trigger.is_some() {
            let author = if self.pressed {
                IntegrityAtom::PromptSlotBound(Box::new(commonfabric_core_kernel::CommandCapture {
                    kernel_name: "bakery.test".into(),
                    subject: did(self.requester),
                    surface: "bakery".into(),
                    event_id: "press".into(),
                    value_digest: harness_records::Digest::of(PROMPT.as_bytes()).to_bytes(),
                }))
            } else {
                IntegrityAtom::AuthoredBy {
                    sender: did(self.requester),
                    message_id: None,
                }
            };
            let authored = Label {
                integrity: vec![author],
                ..Default::default()
            };
            let text = |s: &str| Data::text(&s.into());
            fields = [
                (0, fields.remove(&0).unwrap()),
                (1, fields.remove(&1).unwrap()),
                (3, text("{}")),
                (4, seconds(self.until)),
                (6, text("")),
                (7, Data::Bool(false)),
                (8, text(PROMPT)),
                (9, text(&json!([[PROMPT, authored]]).to_string())),
                (10, text("")),
                (11, text(&self.id())),
                (12, principal(self.requester)),
                (13, text("")),
                (14, text(r#"{"type":"string"}"#)),
                (15, text(status)),
                (16, text("[]")),
            ]
            .into();
        }
        let labels = 1 + fields.len() + 3 * self.history.len();
        let mut w = Writer::payload();
        w.u32(u32::from(delta)).unwrap();
        if delta {
            w.byte(3).unwrap();
        }
        for n in [1, 0, 0, if delta { 1 } else { 2 }] {
            w.u32(n).unwrap();
        }
        if !delta {
            w.byte(1).unwrap();
            w.bytes(&self.row_id()).unwrap();
            w.u32(0).unwrap();
        }
        w.byte(2).unwrap();
        w.bytes(&self.row_id()).unwrap();
        w.byte(1).unwrap();
        w.u32(0).unwrap();
        evidence::encode(&mut w, &Label::default()).unwrap();
        if let Some(status) = self.listing {
            // A delta changes only the status, so the worker must retain
            // the source space and the request ID from the baseline.
            let mut columns = vec![(2, Data::text(&status.into()))];
            if !delta {
                columns.insert(0, (1, Data::Bytes(vec![24; 32])));
                columns.push((21, Data::text(&did(3).as_str().into())));
            }
            w.u32(columns.len() as u32).unwrap();
            for (column, value) in columns {
                w.u32(column).unwrap();
                w.bytes(&[1, 0, 1]).unwrap();
                server::values(&mut w, &value, 0).unwrap();
                for n in [1, 0, 0] {
                    w.u32(n).unwrap();
                }
            }
            return w.finish();
        }
        w.u32(1).unwrap();
        w.u32(1).unwrap();
        w.bytes(&[1, 0, 1]).unwrap();
        server::values(&mut w, &Data::Record(fields), 0).unwrap();
        w.u32(labels as u32).unwrap();
        for i in 0..labels {
            if let Some(stamp) = &self.trigger {
                w.u32(1).unwrap();
                if i == 0 {
                    evidence::encode(&mut w, stamp).unwrap();
                }
            } else if let Some(response) = &self.response
                && i == labels - 2 - usize::from(self.progress)
            {
                w.u32(if self.author.is_some() { 2 } else { 1 }).unwrap();
                evidence::encode(&mut w, response).unwrap();
            } else if let Some(author) = self.author
                && i == labels - 5 - usize::from(self.progress)
            {
                w.u32(1).unwrap();
                evidence::encode(
                    &mut w,
                    &Label {
                        integrity: vec![IntegrityAtom::AuthoredBy {
                            sender: did(author),
                            message_id: None,
                        }],
                        ..Default::default()
                    },
                )
                .unwrap();
            } else {
                w.u32(0).unwrap();
            }
        }
        w.u32(0).unwrap();
        w.finish()
    }

    pub fn announcement(&self, worker: &mut Worker, status: &str) -> EventMessage {
        let event = worker.event(ANNOUNCE);
        let queue = Address::new(
            Authority::new(
                "127.0.0.1",
                Some(self.listener.local_addr().unwrap().port()),
            )
            .unwrap(),
            Some(did(3)),
            Some(Entity::SpaceInstance),
            vec![],
        )
        .unwrap();
        let args = [
            did(3),
            hex::encode([24; 32]),
            queue.to_string(),
            status.to_owned(),
        ];
        let fields = args
            .iter()
            .enumerate()
            .map(|(i, s)| (i as u32, Argument::Text(s.as_str().into())))
            .collect();
        assert_eq!(event.arguments, encode_arguments(&fields).unwrap());
        event
    }

    pub fn check_arguments(&self, worker: &Worker, event: &EventMessage, text: &str) {
        let argument = match event.handler {
            CLAIM | RENEW => Argument::Number(Number::new(worker.lease as f64)),
            RESULT | PROGRESS => Argument::Text(text.into()),
            _ => panic!("Unexpected verb"),
        };
        assert_eq!(
            event.arguments,
            encode_arguments(
                &[
                    (0, Argument::Text(self.id().as_str().into())),
                    (1, argument)
                ]
                .into()
            )
            .unwrap()
        );
    }

    pub fn apply(&mut self, worker: &mut Worker, event: &EventMessage, text: &str) -> bool {
        self.apply_at(worker, event, text, now())
    }

    pub fn apply_at(
        &mut self,
        worker: &mut Worker,
        event: &EventMessage,
        text: &str,
        time: u64,
    ) -> bool {
        self.check_arguments(worker, event, text);
        // Engine handlers receive the start of the current second.
        let time = time / 1000 * 1000;
        let accepted = worker.elevated == self.response.is_some()
            && self.requester == 1
            && self.result.is_none()
            && !self.canceled
            && match event.handler {
                CLAIM => self.until <= time && worker.lease <= 45_000,
                RENEW => self.holds(worker.signer) && worker.lease <= 45_000,
                RESULT => self
                    .history
                    .last()
                    .is_some_and(|entry| entry.0 == worker.signer),
                _ => self.holds(worker.signer),
            };
        if accepted {
            match event.handler {
                CLAIM => {
                    self.history.push((worker.signer, time));
                    self.until = time + worker.lease;
                }
                RENEW => self.until = time + worker.lease,
                RESULT => self.result = Some(text.into()),
                _ => {}
            }
        }
        worker.reply(event, accepted);
        if accepted {
            worker.update(self);
        }
        accepted
    }
    pub fn holds(&self, signer: u8) -> bool {
        self.history.last().is_some_and(|h| h.0 == signer) && self.until > now() / 1000 * 1000
    }
    fn discover(&self, offers: &[&str]) {
        let mut body = json!({"identity":key(99).did().as_str(),"socket":"/ws","offers":offers,"requires":["base"]});
        let plan = if self.connector { PLAN.0 } else { [6; 32] };
        body["system_patterns"] = json!({"harness_requests_plan": hex::encode(plan)});
        let host = self.listener.local_addr().unwrap().to_string();
        sign_description(&key(99), &host, &mut body).unwrap();
        let (mut stream, _) = self.listener.accept().unwrap();
        for line in BufReader::new(&stream).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let text = body.to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        )
        .unwrap();
    }

    fn open(&self, signer: u8) -> (Socket, bool, [u8; 32]) {
        self.discover(&peer_session::OFFERS);
        let (stream, _) = self.listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(15)))
            .unwrap();
        let mut ws = tungstenite::accept_hdr(stream, |_: &Request, mut r: Response| {
            r.headers_mut()
                .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
            Ok(r)
        })
        .unwrap();
        let offers = peer_session::OFFERS.map(String::from).to_vec();
        send(
            &mut ws,
            Control::Challenge {
                nonce: peer_session::CHALLENGE,
                identity: key(99).did().to_string(),
                time: now(),
                offers: offers.clone(),
                requires: vec![],
            }
            .encode()
            .unwrap(),
        );
        let Some(Control::Open(open)) = Control::decode(&ws.read().unwrap().into_data()) else {
            panic!("Expected open")
        };
        assert_eq!(open.signing_key, key(signer).public_key());
        assert_eq!(open.chain.len(), 1);
        for feature in peer_session::OFFERS {
            assert!(open.requires.iter().any(|s| s == feature));
        }
        let scope = Scope::decode(open.scope.as_ref().unwrap()).unwrap();
        // The signing key is in its own field, so an issuer that signs the
        // `open` as well has no entry among the keys.
        let issuer_key = *key(1).public_key();
        assert!(open.keys.iter().all(|held| held == &issuer_key));
        assert_eq!(open.keys.is_empty(), signer == 1);
        let chain = Delegation::decode_detached(&open.chain[0], &|_| Some(issuer_key)).unwrap();
        assert_eq!(chain.issuer, *key(1).did());
        assert_eq!(chain.delegate, *key(signer).did());
        assert!(!scope.further);
        let elevated = !scope.reads.unwrap().is_empty();
        let principal = did(signer);
        let signature = key(99)
            .try_sign1(&welcome_bytes(&open.client_nonce, &principal))
            .unwrap();
        let binding = peer_session::binding(&key(99), &key(signer), &open.client_nonce);
        let welcome = Control::Welcome {
            offers,
            principal,
            expires: now() + 300000,
            renewal_nonce: [3; 16],
            retry_window_ms: 60000,
            limits: Limits {
                message: 65536,
                max_event_bytes: None,
                max_value_bytes: None,
                window: self.window,
                events_per_second: 10,
            },
            token: [1; 32],
            server_key: Some(key(99).public_key().to_vec()),
            server_signature: signature.to_vec(),
        }
        .encode()
        .unwrap();
        send(&mut ws, binding.attach(&welcome).unwrap());
        (ws, elevated, binding.session_anchor)
    }
}
type Socket = WebSocket<TcpStream>;
fn send(ws: &mut Socket, bytes: Vec<u8>) {
    ws.send(Message::Binary(bytes.into())).unwrap()
}

fn exports(counted: bool) -> Vec<Export> {
    let verb = |id, name: &str, fields: &[&str]| Export {
        id,
        name: name.into(),
        kind: ExportKind::Verb,
        description: None,
        parameters: vec![],
        rows: None,
        event: Some(Type::Record(
            fields
                .iter()
                .enumerate()
                .map(|(i, name)| Field {
                    id: i as u32,
                    name: (*name).into(),
                    optional: false,
                    label: String::new(),
                    ty: Type::Scalar(if *name == "leaseMs" { "number" } else { "text" }.into()),
                })
                .collect(),
        )),
        result: Some(Type::Scalar("unit".into())),
        effects: vec!["write".into()],
        requirements: vec![],
        work: WorkCounts {
            rows_returned: true,
            changes_since_read: false,
            relations_scanned: Default::default(),
            reference_hops: 0,
            other_spaces: 0,
            first_result_round_trips: 1,
        },
        needs_person: false,
        callable: Some(Callable::Meets),
    };
    let query = |id, name| Export {
        kind: ExportKind::Query,
        event: None,
        result: None,
        rows: Some(Type::Record(vec![])),
        callable: None,
        effects: vec![],
        ..verb(id, name, &[])
    };
    let mut exports = vec![
        query(0, "requests"),
        verb(CLAIM, "claim", &["requestId", "leaseMs"]),
        verb(RENEW, "renew", &["requestId", "leaseMs"]),
        verb(RESULT, "recordResult", &["requestId", "result"]),
        verb(PROGRESS, "reportProgress", &["requestId", "message"]),
        verb(
            ANNOUNCE,
            "announceAgent",
            &["space", "requestId", "queue", "status"],
        ),
    ];
    if counted {
        exports.push(query(HOPS, "hops"));
    }
    exports
}

pub struct Worker {
    child: Child,
    ws: Socket,
    subscription: Option<Socket>,
    signer: u8,
    lease: u64,
    elevated: bool,
    anchor: [u8; 32],
    seq: u64,
    sub: u32,
    /// Whether the queue states counts.
    counted: bool,
    space: Label,
    replaced: bool,
    /// How often the worker resolved the address of the queue.
    resolved: u32,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn subscribe(&mut self, pattern: &Pattern) {
        let ClientMessage::Subscribe(sub) = self.next() else {
            panic!("Expected a follow")
        };
        if pattern.listing.is_some() {
            assert_eq!(sub.instance, SPACE);
            assert_eq!(sub.space, key(1).did().digest());
            assert_eq!(
                sub.parameters,
                commonfabric_core_client::Read::request_history().parameters
            );
        }
        self.sub = sub.sub_id;
        self.first(sub, pattern.projection(false));
    }

    pub fn reconnect(&mut self, pattern: &Pattern) {
        self.ws
            .get_mut()
            .shutdown(std::net::Shutdown::Both)
            .unwrap();
        (self.ws, self.elevated, self.anchor) = pattern.open(self.signer);
        self.seq = 0;
        self.subscribe(pattern);
    }

    pub fn control(&mut self) -> super::support::Client {
        super::support::Client {
            connection: harness_kit::binary::Connection::new(
                self.child.stdin.take().unwrap(),
                self.child.stdout.take().unwrap(),
            ),
        }
    }

    pub fn stop(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }

    pub fn superseded(&mut self) {
        self.reports("superseded");
    }

    /// Waits until the worker's standard error contains `text`.
    pub fn reports(&mut self, text: &'static str) {
        let stderr = self.child.stderr.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let deadline = std::time::Instant::now() + super::support::LIMIT;
        let mut said = vec![];
        while let Ok(line) =
            rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        {
            if line.contains(text) {
                return;
            }
            said.push(line);
        }
        panic!("the worker never reported {text:?}, only {said:#?}");
    }

    /// The plan of the queue's instance. The worker resolves the queue when it
    /// connects, when it describes it and when it subscribes. A `replaced` one
    /// changes before the last of these.
    fn plan(&self) -> PlanHash {
        if self.replaced && self.resolved > 2 {
            PlanHash([5; 32])
        } else {
            PLAN
        }
    }

    fn next(&mut self) -> ClientMessage {
        loop {
            let bytes = self.ws.read().unwrap().into_data();
            let seq = self.seq + 1;
            let reply = if let Some(r) = Resolve::decode(&bytes) {
                self.resolved += u32::from(!r.address.ends_with("/~space"));
                ResolvedMessage {
                    seq,
                    request_id: r.request_id,
                    result: Resolved::Found {
                        kind: resolve::Kind::Instance {
                            lineage: LineageId(INSTANCE),
                            plan: self.plan(),
                        },
                        space: key(1).did().digest(),
                        entity: if r.address.ends_with("/~space") {
                            SPACE
                        } else {
                            INSTANCE
                        },
                        canonical: r.address,
                    },
                }
                .encode()
                .unwrap()
            } else if let Some(d) = Describe::decode(&bytes) {
                let description = Described {
                    origins: None,
                    seq,
                    request_id: d.request_id,
                    lineage: LineageId(INSTANCE),
                    plan_hash: self.plan(),
                    system: false,
                    exports: exports(self.counted),
                    existence: Some(ObservationLabel {
                        id: 1,
                        label: if d.instance == SPACE {
                            self.space.clone()
                        } else {
                            Default::default()
                        },
                    }),
                    indexes: vec![],
                }
                .encode()
                .unwrap();
                peer_session::with_key(&description, &key(1), None)
            } else if let Some(q) = OutcomeQuery::decode(&bytes) {
                Settled {
                    seq,
                    request_id: q.request_id,
                    state: SettledState::NotRecordedWithRestore {
                        trimmed_before_ms: 0,
                        restore: commonfabric_core_protocol::outcome_query::RestoreGeneration {
                            generation: 1,
                            journal_gap_gen: None,
                        },
                    },
                }
                .encode()
                .unwrap()
            } else if let Ok(signed) = interaction::Signed::decode(&bytes) {
                let invocation =
                    peer_session::verify(signed, self.anchor, &key(self.signer), &key(1));
                let interaction::Action::Event(event) = invocation.action else {
                    panic!("Expected event")
                };
                assert!(event.dependencies.is_empty());
                return ClientMessage::Event(EventMessage {
                    client_event_id: invocation.client_event_id,
                    space: key(1).did().digest().to_vec(),
                    instance: event.target.instance.to_vec(),
                    plan: Some(event.plan_hash),
                    handler: event.target.handler,
                    created_at_ms: invocation.created_at_ms as f64,
                    owning_row: event.target.owning_row.map(|r| r.to_vec()),
                    arguments: event.arguments,
                    session_values: event.session_scope_values,
                    dependencies: vec![],
                    evidence: Some(bytes.to_vec()),
                    statement: vec![],
                });
            } else {
                let message = ClientMessage::decode(&bytes).unwrap();
                assert!(
                    !matches!(message, ClientMessage::Event(_)),
                    "Unsigned event"
                );
                return message;
            };
            self.seq = seq;
            send(&mut self.ws, reply);
        }
    }
    pub fn next_page(&mut self, after: u8, pattern: &Pattern) {
        let ClientMessage::Subscribe(sub) = self.next() else {
            panic!("Expected a follow of the next page")
        };
        assert_eq!(sub.window.cursor, [after; 32]);
        self.sub = sub.sub_id;
        self.first(sub, pattern.projection(false));
    }

    /// Answers the read of the request's count, which comes before the claim.
    pub fn count(&mut self, pattern: &Pattern) {
        let ClientMessage::Subscribe(sub) = self.next() else {
            panic!("Expected a read of the count")
        };
        assert_eq!(sub.view, HOPS);
        let request = Argument::Text(pattern.id().as_str().into());
        assert_eq!(sub.parameters, encode_parameters(&[request]).unwrap());
        let mut w = Writer::payload();
        for n in [0, 1, HOPS, 0, u32::from(pattern.count.is_some())] {
            w.u32(n).unwrap();
        }
        if let Some(count) = pattern.count {
            w.byte(2).unwrap();
            w.bytes(&pattern.row_id()).unwrap();
            w.byte(1).unwrap();
            w.u32(0).unwrap();
            evidence::encode(&mut w, &Label::default()).unwrap();
            // The only field, and its value without a label or a reference.
            w.u32(1).unwrap();
            w.u32(0).unwrap();
            w.bytes(&[1, 0, 1]).unwrap();
            server::values(&mut w, &Data::number(count), 0).unwrap();
            w.u32(0).unwrap();
            w.u32(0).unwrap();
        }
        self.first(sub, w.finish());
    }

    pub fn event(&mut self, handler: u32) -> EventMessage {
        let e = self.any_event();
        assert_eq!(e.handler, handler);
        e
    }

    /// Reads an event of `handler` and accepts every renewal before it. A
    /// slow machine can take longer than a short lease leaves between two.
    pub fn event_after_renewals(&mut self, handler: u32, pattern: &mut Pattern) -> EventMessage {
        loop {
            let e = self.any_event();
            if e.handler == handler {
                return e;
            }
            assert_eq!(e.handler, RENEW);
            assert!(pattern.apply(self, &e, ""));
        }
    }

    fn any_event(&mut self) -> EventMessage {
        let e = loop {
            match self.next() {
                ClientMessage::Event(e) => break e,
                ClientMessage::Subscribe(sub) => {
                    // An empty final page follows the last full one.
                    assert_eq!(sub.window.cursor, [1; 32]);
                    self.first(sub, vec![0; 8]);
                }
                _ => panic!("Expected event"),
            }
        };
        assert_eq!(e.instance, INSTANCE);
        assert_eq!(e.plan, Some(PLAN.0));
        e
    }
    fn first(&mut self, sub: SubscribeMessage, rows: Vec<u8>) {
        self.seq += 1;
        send(
            &mut self.ws,
            ServerMessage::First(FirstMessage {
                seq: self.seq,
                request_id: sub.request_id,
                sub_id: sub.sub_id,
                positions: Default::default(),
                dictionaries: Default::default(),
                rows,
                support_rows: vec![],
                changes: None,
            })
            .encode()
            .unwrap(),
        );
    }
    pub fn update(&mut self, pattern: &Pattern) {
        self.seq += 1;
        send(
            &mut self.ws,
            FrameMessage {
                seq: self.seq,
                deltas: vec![SubscriptionDelta {
                    sub_id: self.sub,
                    request_id: None,
                    positions: Default::default(),
                    delta: pattern.projection(true),
                }],
                ..Default::default()
            }
            .encode_batch(1, &[])
            .unwrap(),
        );
    }
    pub fn reply(&mut self, event: &EventMessage, accepted: bool) {
        let disposition = if accepted {
            Disposition::Committed {
                positions: Default::default(),
                result: Shown::Value(Data::Unit),
                minted: vec![],
            }
        } else {
            Disposition::Refused {
                reason: outcome::ReceivedReason::plain(outcome::ReasonClass::Label),
            }
        };
        self.receipt(event, disposition);
    }

    pub fn receipt(
        &mut self,
        event: &EventMessage,
        disposition: Disposition<outcome::ReceivedReason>,
    ) {
        self.seq += 1;
        let kind = Outcome::Receipt(Box::new(outcome::Outcome {
            event: Some(event.client_event_id.clone()),
            request: None,
            generation: 1,
            disposition,
            not_kept: vec![],
            observation: None,
        }));
        send(
            &mut self.ws,
            FrameMessage {
                seq: self.seq,
                replies: vec![EventOutcome {
                    client_event_id: event.client_event_id.clone(),
                    kind,
                }],
                ..Default::default()
            }
            .encode_batch(1, &[])
            .unwrap(),
        );
    }
}
