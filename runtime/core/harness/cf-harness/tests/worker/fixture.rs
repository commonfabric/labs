//! A signed engine peer with the HarnessRequests record and guards of
//! t_effect_19. Each test controls the release of receipts and deltas.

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
    argument::{Argument, encode_arguments},
    describe::{Callable, Describe, Described, Export, ExportKind, Field, Type},
    lifecycle::{PROTOCOL, WRITE_BOUND, description_bytes, welcome_bytes},
    outcome::{self, Disposition, ObservationLabel, Shown, Value as Data},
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
pub const PROMPT: &str = "Order two loaves.";
const INSTANCE: [u8; 32] = [9; 32];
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
    pub authored: bool,
    trigger: Option<Label>,
    pub progress: bool,
    pub history: Vec<(u8, u64)>,
    pub until: u64,
    pub result: Option<String>,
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
            authored: true,
            trigger: None,
            progress: false,
            history: vec![],
            until: 0,
            result: None,
        }
    }

    // A claimed stock request with a confidential key and public command.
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
            Some(Entity::Row(INSTANCE)),
            vec![],
        )
        .unwrap();
        let queue = json!({
            "profile":self.profile,"surface":"worker","lease_ms":lease,"progress_ms":1500,
            "fabric":{"target":target.to_string(),"identity":path.join("agent"),"delegation":[path.join("link")],
                    "deployment":did(99),"journal":path.join("journal")}});
        let mut queues = vec![queue.clone()];
        if self.expired_person {
            let expired = Delegation::issue(
                &key(4),
                key(signer).did().clone(),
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
        world.configure(&json!({"surfaces":{"worker":[did(1)]},"requests":queues}));
        let child = world
            .command("serve")
            .args(["--requests", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (ws, elevated) = self.open(signer);
        let mut worker = Worker {
            child,
            ws,
            subscription: None,
            signer,
            lease,
            elevated,
            seq: 0,
            sub: 0,
        };
        worker.subscribe(self);
        if self.trigger.is_some() {
            // Keep the subscription alive while the worker uses its
            // response-bound session for the result.
            let (ws, elevated) = self.open(signer);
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
        let status = if self.result.is_some() {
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
            let command = Label {
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: did(self.requester),
                    message_id: None,
                }],
                ..Default::default()
            };
            let text = |s: &str| Data::text(&s.into());
            fields = [
                (0, principal(2)),
                (1, fields.remove(&1).unwrap()),
                (3, text("{}")),
                (4, seconds(self.until)),
                (6, text("")),
                (7, Data::Bool(false)),
                (8, text(PROMPT)),
                (9, text(&json!([[PROMPT, command]]).to_string())),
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
            } else if self.authored && i == labels - 5 - usize::from(self.progress) {
                w.u32(1).unwrap();
                evidence::encode(
                    &mut w,
                    &Label {
                        integrity: vec![IntegrityAtom::AuthoredBy {
                            sender: did(self.requester),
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
        let accepted = !worker.elevated
            && self.requester == 1
            && self.result.is_none()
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
        let mut body = json!({"identity":key(99).did().as_str(),"socket":"/ws","offers":offers});
        let host = self.listener.local_addr().unwrap().to_string();
        body["signature"] = json!(hex::encode(
            key(99).try_sign(&description_bytes(&host, &body)).unwrap()
        ));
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

    fn open(&self, signer: u8) -> (Socket, bool) {
        self.discover(&["base", WRITE_BOUND]);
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
        let offers = vec!["base".into(), WRITE_BOUND.into()];
        send(
            &mut ws,
            Control::Challenge {
                nonce: [1; 16],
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
        assert_eq!(open.signing_key, did(signer));
        assert_eq!(open.chain.len(), 1);
        assert!(open.requires.iter().any(|s| s == WRITE_BOUND));
        let scope = Scope::decode(open.scope.as_ref().unwrap()).unwrap();
        let chain = Delegation::decode(&open.chain[0]).unwrap();
        assert_eq!(chain.issuer, *key(1).did());
        assert_eq!(chain.delegate, *key(signer).did());
        assert!(!scope.further);
        let elevated = !scope.reads.unwrap().is_empty();
        let principal = did(signer);
        let signature = key(99)
            .try_sign(&welcome_bytes(&open.client_nonce, &principal))
            .unwrap();
        send(
            &mut ws,
            Control::Welcome {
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
                server_signature: signature.to_vec(),
            }
            .encode()
            .unwrap(),
        );
        (ws, elevated)
    }
}
type Socket = WebSocket<TcpStream>;
fn send(ws: &mut Socket, bytes: Vec<u8>) {
    ws.send(Message::Binary(bytes.into())).unwrap()
}

fn exports() -> Vec<Export> {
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
    vec![
        query(0, "requests"),
        verb(CLAIM, "claim", &["requestId", "leaseMs"]),
        verb(RENEW, "renew", &["requestId", "leaseMs"]),
        verb(RESULT, "recordResult", &["requestId", "result"]),
        verb(PROGRESS, "reportProgress", &["requestId", "message"]),
    ]
}

pub struct Worker {
    child: Child,
    ws: Socket,
    subscription: Option<Socket>,
    signer: u8,
    lease: u64,
    elevated: bool,
    seq: u64,
    sub: u32,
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
        self.sub = sub.sub_id;
        self.first(sub, pattern.projection(false));
    }

    pub fn reconnect(&mut self, pattern: &Pattern) {
        self.ws
            .get_mut()
            .shutdown(std::net::Shutdown::Both)
            .unwrap();
        (self.ws, self.elevated) = pattern.open(self.signer);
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
        let stderr = self.child.stderr.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if line.contains("superseded") {
                    let _ = tx.send(());
                    break;
                }
            }
        });
        rx.recv_timeout(super::support::LIMIT)
            .expect("a durable superseded failure");
    }

    fn next(&mut self) -> ClientMessage {
        loop {
            let bytes = self.ws.read().unwrap().into_data();
            let seq = self.seq + 1;
            let reply = if let Some(r) = Resolve::decode(&bytes) {
                ResolvedMessage {
                    seq,
                    request_id: r.request_id,
                    result: Resolved::Found {
                        kind: resolve::Kind::Instance {
                            lineage: LineageId(INSTANCE),
                            plan: PLAN,
                        },
                        space: key(1).did().digest(),
                        entity: INSTANCE,
                        canonical: r.address,
                    },
                }
                .encode()
                .unwrap()
            } else if let Some(d) = Describe::decode(&bytes) {
                Described {
                    seq,
                    request_id: d.request_id,
                    lineage: LineageId(INSTANCE),
                    plan_hash: PLAN,
                    exports: exports(),
                    existence: Some(ObservationLabel {
                        id: 1,
                        label: Default::default(),
                    }),
                    indexes: vec![],
                }
                .encode()
                .unwrap()
            } else {
                return ClientMessage::decode(&bytes).unwrap();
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

    pub fn event(&mut self, handler: u32) -> EventMessage {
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
        assert_eq!(e.handler, handler);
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
        self.seq += 1;
        let disposition = if accepted {
            Disposition::Committed {
                positions: Default::default(),
                result: Shown::Value(Data::Unit),
                minted: vec![],
            }
        } else {
            Disposition::Refused {
                reason: outcome::Reason::new(outcome::ReasonClass::Policy),
            }
        };
        let kind = Outcome::Receipt(Box::new(outcome::Outcome {
            event: Some(event.client_event_id.clone()),
            request: None,
            generation: 1,
            disposition,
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
