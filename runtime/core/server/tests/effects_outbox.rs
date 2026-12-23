//! Exercises the effect boundary against a file-backed sink across process exits.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, exit},
};

use commonfabric_core_exec::outbox::{
    Failure, OutboxCheck, OutboxRequest, OutboxResponse, RequestId, SinkId, SinkSpec, State,
    idempotency_key, reconciliation,
};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, IntegrityPattern, Label, make_principal,
};
use commonfabric_core_server::{
    auth::did,
    connectors::{Connector, Delivery, Frame, OutboxDispatcher, Progress, Reply},
};
use commonfabric_core_store::{
    binding::Store,
    events::{
        Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId, pending_internal,
    },
    labels::{Grant, LabelStore},
    log::{EventOutcome, RefusalReason},
    members::{Role, Subject},
    schema::outcome::ReasonClass,
    sequencer::{BatchLimits, BatchOptions, BatchReport, EventOverlay, QueuedEvent, Sequencer},
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, Sender};
use tokio_util::sync::CancellationToken;

const OWNER: PrincipalId = PrincipalId([1; 32]);
const WRITER: PrincipalId = PrincipalId([2; 32]);
const SINK: SinkId = [3; 32];
const GRANT: [u8; 32] = [4; 32];
const SITE: SiteId = SiteId([5; 32]);
const DEADLINE: i64 = 2000;

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Received {
    time: i64,
    key: RequestId,
    bytes: Vec<u8>,
    sink: SinkId,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    received: Vec<Received>,
    effects: Vec<RequestId>,
}

enum Mode {
    Immediate,
    Deferred,
    Error(Failure),
    Throw,
    Malformed,
}

struct TestSink {
    path: PathBuf,
    deduplicate: bool,
    mode: Mode,
    sender: Option<Sender<Frame>>,
    cancellation: Option<CancellationToken>,
    complete_end_frame: bool,
}

impl TestSink {
    fn new(dir: &Path, deduplicate: bool) -> Self {
        Self {
            path: dir.join("sink"),
            deduplicate,
            mode: Mode::Immediate,
            sender: None,
            cancellation: None,
            complete_end_frame: false,
        }
    }

    fn record(&self) -> Record {
        if self.path.exists() {
            serde_json::from_slice(&fs::read(&self.path).unwrap()).unwrap()
        } else {
            Record::default()
        }
    }

    fn reply(&self, frame: Frame) {
        self.sender.as_ref().unwrap().try_send(frame).unwrap();
    }
}

impl Connector for TestSink {
    fn sink_id(&self) -> SinkId {
        SINK
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(b"/")
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let mut record = self.record();
        let key = delivery.idempotency_key;
        record.received.push(Received {
            time: delivery.now_ms,
            key,
            bytes: delivery.bytes.to_vec(),
            sink: delivery.sink_id,
        });
        if !self.deduplicate || !record.effects.contains(&key) {
            record.effects.push(key);
        }
        fs::write(&self.path, serde_json::to_vec(&record).unwrap()).unwrap();
        self.cancellation = Some(delivery.cancellation);
        match self.mode {
            Mode::Immediate => Reply::Immediate(Ok(b"ok".to_vec())),
            Mode::Malformed => Reply::Immediate(Ok(vec![0xff])),
            Mode::Error(reason) => Reply::Immediate(Err(reason)),
            Mode::Throw => panic!("connector failed"),
            Mode::Deferred => {
                let (tx, rx) = mpsc::channel(4);
                self.sender = Some(tx);
                Reply::Deferred(rx)
            }
        }
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        std::str::from_utf8(bytes).is_ok()
    }

    fn complete_end_frame(&self) -> bool {
        self.complete_end_frame
    }
}

fn restricted() -> Label {
    Label {
        confidentiality: vec![vec![Atom::Service("restricted".into())]],
        ..Default::default()
    }
}

fn stamp() -> IntegrityAtom {
    IntegrityAtom::PolicyCertified {
        policy_id: "sink".into(),
        enforcer: None,
    }
}

fn spec(idempotent: bool) -> SinkSpec {
    SinkSpec {
        sink_id: SINK,
        ceiling: restricted().confidentiality,
        integrity: vec![stamp()],
        response_confidentiality: vec![],
        repeatable: true,
        idempotent,
        max_retries: 0,
        max_response_bytes: 4096,
    }
}

fn open(dir: &Path, spec: SinkSpec) -> OutboxDispatcher {
    OutboxDispatcher::open(
        Store::open(dir.join("space")).unwrap(),
        BTreeMap::from([(SINK, spec)]),
    )
    .unwrap()
}

fn setup(dir: &Path) {
    let mut store = Store::open(dir.join("space")).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    store
        .set_member(Subject::Principal(WRITER), Some(Role::Writer))
        .unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            assert_eq!(tx.intern_class(restricted())?, 1);
            tx.intern_class(Label {
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: did(&WRITER.0),
                    message_id: None,
                }],
                ..restricted()
            })?;
            tx.record_grant(Grant {
                id: GRANT,
                kind: "send".into(),
                resource: SINK,
                grantee: Atom::User(did(&WRITER.0)),
                deadline: None,
            })
        })
        .unwrap();
    // Allocate the source events from the same space as response ingress.
    let mut admission =
        EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap();
    for expected in 1..=2 {
        let target = EventTarget {
            instance: [6; 32],
            handler: 0,
            owning_row: None,
        };
        let Admission::New(admitted) = admission.admit(WRITER, target, None, 1000, 1000).unwrap()
        else {
            panic!()
        };
        assert_eq!(admitted.ingress(), expected);
    }
}

fn request() -> OutboxRequest {
    OutboxRequest {
        sink_id: SINK,
        site: SITE,
        ordinal: 0,
        payload_bytes: b"/value".to_vec(),
        request_label: 2,
        branch_label: 0,
        grant: GRANT,
        expires_at_ms: DEADLINE,
        response_target: EventTarget {
            instance: [6; 32],
            handler: 7,
            owning_row: None,
        },
    }
}

fn event(ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: WRITER.0,
        target: vec![6; 32],
        retry_key: None,
        plan_hash: [7; 32],
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 1000,
        random_seed: [8; 32],
    }
}

fn submit(
    d: &mut OutboxDispatcher,
    spec: SinkSpec,
    ingress: u64,
    requests: Vec<OutboxRequest>,
) -> BatchReport {
    let sinks = BTreeMap::from([(SINK, spec)]);
    let check = OutboxCheck {
        sinks: &sinks,
        subject: did,
    };
    let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
    check
        .submit(
            &mut seq,
            vec![event(ingress)],
            BatchOptions {
                coarse_time_ms: 1000,
                ..Default::default()
            },
            |_, _| {
                Ok((
                    EventOverlay::new(EventOutcome::Accepted(vec![])),
                    requests.clone(),
                ))
            },
        )
        .unwrap()
}

fn enqueue(d: &mut OutboxDispatcher, spec: SinkSpec) -> RequestId {
    let result = submit(d, spec, 1, vec![request()]);
    assert_eq!(result.accepted, 1);
    let key = result.outbox[0].idempotency_key;
    assert_eq!(d.outbox().ready().unwrap(), [key]);
    key
}

fn fixture() -> (tempfile::TempDir, OutboxDispatcher, RequestId, TestSink) {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let id = enqueue(&mut d, spec(true));
    let sink = TestSink::new(dir.path(), true);
    (dir, d, id, sink)
}

fn assert_settled(d: &OutboxDispatcher, id: RequestId, state: State, response: OutboxResponse) {
    let outbox = d.outbox();
    assert_eq!(outbox.request(id).unwrap().unwrap().state, state);
    assert!(outbox.ready().unwrap().is_empty());
    let result = outbox.response(id).unwrap().unwrap();
    assert_eq!(result.response, response);
    let pending = outbox
        .store()
        .reader()
        .unwrap()
        .read(pending_internal)
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].event.ingress(), result.ingress);
    assert_eq!(pending[0].event.target(), request().response_target);
    let labels = LabelStore::open(outbox.store()).unwrap();
    let class = labels.class_shape(result.label).unwrap();
    assert_eq!(class.integrity(), [stamp()]);
    assert_eq!(class.confidentiality(), restricted().confidentiality);
}

#[test]
fn the_commit_refuses_the_whole_overlay_for_a_hidden_payload_or_branch() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut public = spec(true);
    public.ceiling.clear();
    let mut d = open(dir.path(), public.clone());
    let mut sink = TestSink::new(dir.path(), true);
    for ingress in 1..=2 {
        let visible = OutboxRequest {
            request_label: 0,
            ordinal: 1,
            ..request()
        };
        let mut hidden = request();
        if ingress == 2 {
            hidden.request_label = 0;
            hidden.branch_label = 1;
        }
        let report = submit(&mut d, public.clone(), ingress, vec![visible, hidden]);
        assert_eq!(report.refused, 1);
        assert_eq!(
            report.outcomes[0].1,
            EventOutcome::Refused(RefusalReason::class(ReasonClass::Policy))
        );
        assert!(report.outbox.is_empty());
        assert!(d.outbox().ready().unwrap().is_empty());
    }
    d.dispatch(&mut sink, 1010).unwrap();
    assert!(sink.record().received.is_empty());
}

#[test]
fn an_unparseable_destination_never_reaches_send() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let id = submit(
        &mut d,
        spec(true),
        1,
        vec![OutboxRequest {
            payload_bytes: b"bad".to_vec(),
            ..request()
        }],
    )
    .outbox[0]
        .idempotency_key;
    let mut sink = TestSink::new(dir.path(), true);
    d.dispatch(&mut sink, 1010).unwrap();
    assert!(sink.record().received.is_empty());
    assert_settled(
        &d,
        id,
        State::Canceled,
        OutboxResponse::Error(Failure::Destination),
    );
}

fn stopped(change: impl FnOnce(&mut OutboxDispatcher, RequestId), at: i64, reason: Failure) {
    let (_dir, mut d, id, mut sink) = fixture();
    change(&mut d, id);
    d.dispatch(&mut sink, at).unwrap();
    assert!(sink.record().received.is_empty());
    assert_eq!(d.outbox().request(id).unwrap().unwrap().attempt, 0);
    assert_settled(
        &d,
        id,
        if reason == Failure::Expired {
            State::Expired
        } else {
            State::Canceled
        },
        OutboxResponse::Error(reason),
    );
}

#[test]
fn a_tightened_ceiling_stops_dispatch() {
    stopped(
        |d, _| d.sinks_mut().get_mut(&SINK).unwrap().ceiling.clear(),
        1010,
        Failure::Denied,
    );
}

#[test]
fn revoking_the_grant_stops_dispatch() {
    stopped(
        |d, _| {
            let store = d.store_mut();
            LabelStore::open(store)
                .unwrap()
                .write(store, |tx| tx.record_revocation(GRANT))
                .unwrap();
        },
        1010,
        Failure::Denied,
    );
}

#[test]
fn losing_the_writer_role_stops_dispatch() {
    stopped(
        |d, _| {
            d.store_mut()
                .set_member(Subject::Principal(WRITER), Some(Role::Reader))
                .unwrap()
        },
        1010,
        Failure::Denied,
    );
}

#[test]
fn expiry_stops_dispatch_at_the_deadline() {
    stopped(|_, _| {}, DEADLINE, Failure::Expired);
}

#[test]
fn canceling_before_reservation_stops_dispatch() {
    stopped(
        |d, id| assert!(d.cancel(id).unwrap()),
        1010,
        Failure::Canceled,
    );
}

fn crash(point: &str, deduplicate: bool) {
    if let Some(dir) = std::env::var_os("OUTBOX_CRASH_DIR") {
        let dir = Path::new(&dir);
        let mut d = open(dir, spec(deduplicate));
        enqueue(&mut d, spec(deduplicate));
        if point == "Committed" {
            exit(79);
        }
        d.dispatch_with(&mut TestSink::new(dir, deduplicate), 1010, |_, step| {
            if format!("{step:?}") == point {
                exit(79);
            }
        })
        .unwrap();
        panic!("missing crash point");
    }
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env("OUTBOX_CRASH_DIR", dir.path())
        .output()
        .unwrap();
    assert_eq!(
        status.status.code(),
        Some(79),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
    let mut sink = TestSink::new(dir.path(), deduplicate);
    let before = sink.record().received.len();
    let mut d = open(dir.path(), spec(deduplicate));
    let identity = d.outbox().store().space_identity().unwrap();
    let id = idempotency_key(&identity, 1, SITE, 0);
    d.dispatch(&mut sink, 1020).unwrap();
    drop(d);
    let mut d = open(dir.path(), spec(deduplicate));
    d.dispatch(&mut sink, 1030).unwrap();
    let record = sink.record();
    let fenced = !deduplicate && matches!(point, "Reserved" | "Sent");
    let sent = matches!(point, "Sent" | "Recorded" | "Delivered");
    assert_eq!(before, usize::from(sent));
    assert!(
        record
            .received
            .iter()
            .all(|r| r.key == id && r.sink == SINK && r.bytes == b"/value")
    );
    if fenced {
        assert_eq!(record.received.len(), before);
        assert_eq!(record.effects.len(), before);
        assert_settled(&d, id, State::Fenced, OutboxResponse::Unknown);
        assert_eq!(reconciliation(d.outbox(), OWNER).unwrap(), [id]);
        assert!(reconciliation(d.outbox(), WRITER).is_err());
        assert!(d.outbox().egress(id, 1).unwrap().is_none());
    } else {
        assert_eq!(record.effects, [id]);
        assert_eq!(record.received.len(), 1 + usize::from(point == "Sent"));
        assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
        assert_eq!(
            d.outbox().egress(id, 1).unwrap().unwrap().recorded_at_ms,
            if matches!(point, "Recorded" | "Delivered") {
                1010
            } else {
                1020
            }
        );
    }
}

macro_rules! crash_tests {
    ($($step:ident => $dedup:ident, $plain:ident;)*) => {$(
        #[test]
        fn $dedup() { crash(stringify!($step),true); }
        #[test]
        fn $plain() { crash(stringify!($step),false); }
    )*};
}

crash_tests! {
    Committed => deduplicating_after_commit, plain_after_commit;
    Verified => deduplicating_after_verification, plain_after_verification;
    Reserved => deduplicating_after_reservation, plain_after_reservation;
    Sent => deduplicating_after_send, plain_after_send;
    Recorded => deduplicating_after_egress, plain_after_egress;
    Delivered => deduplicating_after_response, plain_after_response;
}

#[test]
fn a_handler_requiring_author_integrity_refuses_a_write_from_the_response() {
    let (_dir, mut d, id, mut sink) = fixture();
    d.dispatch(&mut sink, 1010).unwrap();
    assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
    let pending = d
        .outbox()
        .store()
        .reader()
        .unwrap()
        .read(pending_internal)
        .unwrap()
        .pop()
        .unwrap()
        .event;
    let response = d
        .outbox()
        .response_for_ingress(pending.ingress())
        .unwrap()
        .unwrap();
    assert_eq!(response.request_id, id);
    let labels = LabelStore::open(d.outbox().store()).unwrap();
    let floor = Clearance::new(
        &make_principal(1, &[]),
        &[IntegrityPattern::AuthoredBy {
            sender: Some(did(&WRITER.0)),
            message_id: None,
        }],
        labels.position(),
    );
    let allowed = |class| {
        labels
            .dictionary()
            .satisfies_integrity_id(&floor, labels.label(class).unwrap())
            .unwrap()
    };
    assert!(allowed(request().request_label));
    let mut event = event(response.ingress);
    event.target = pending.target().encode();
    event.arguments.push(response.argument().unwrap());
    let mut check = |input: &QueuedEvent,
                     _: &commonfabric_core_store::sequencer::OverlayView<'_>,
                     _: &EventOverlay| {
        allowed(input.arguments[0].label)
            .then_some(())
            .ok_or(RefusalReason::class(ReasonClass::Policy))
    };
    let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
    let report = seq
        .submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut commonfabric_core_store::sequencer::OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay
                    .rule_firings
                    .push(commonfabric_core_store::sequencer::RuleFiring {
                        source_ingress: response.ingress,
                        rule: 1,
                        ingress: response.ingress + 1,
                        principal: WRITER.0,
                        target: pending.target().encode(),
                    });
                Ok(overlay)
            },
            BatchOptions {
                check: Some(&mut check),
                coarse_time_ms: 1010,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(report.refused, 1);
    assert!(report.rule_firings.is_empty());
    assert!(
        seq.store()
            .reader()
            .unwrap()
            .read(pending_internal)
            .unwrap()
            .is_empty()
    );
}

// Copy a quiescent space including any retained WAL. Both worlds share the
// mint and admitted ingress IDs, so even the opaque keys must match.
fn copy_space(from: &Path, to: &Path) {
    for name in ["space", "space-wal", "space.members", "space.outbox"] {
        if from.join(name).exists() {
            fs::copy(from.join(name), to.join(name)).unwrap();
        }
    }
}

#[test]
fn paired_worlds_send_identical_bytes_keys_and_ticks_to_the_sink() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    setup(first.path());
    copy_space(first.path(), second.path());
    let world = |dir: &Path, secret: &[u8]| {
        let mut public = spec(true);
        public.ceiling.clear();
        let mut d = open(dir, public.clone());
        let mut sink = TestSink::new(dir, true);
        let mut private_event = event(1);
        private_event
            .arguments
            .push(commonfabric_core_store::log::LoggedArgument {
                value: secret.to_vec(),
                label: 1,
            });
        let sinks = BTreeMap::from([(SINK, public.clone())]);
        let check = OutboxCheck {
            sinks: &sinks,
            subject: did,
        };
        let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
        let report = check
            .submit(
                &mut seq,
                vec![private_event],
                BatchOptions::default(),
                |event, _| {
                    let input = &event.arguments[0];
                    let hidden = OutboxRequest {
                        payload_bytes: input.value.clone(),
                        request_label: input.label,
                        ..request()
                    };
                    Ok((
                        EventOverlay::new(EventOutcome::Accepted(vec![])),
                        vec![hidden],
                    ))
                },
            )
            .unwrap();
        assert_eq!(report.refused, 1);
        let logged = seq
            .store()
            .reader()
            .unwrap()
            .read(|snapshot| {
                commonfabric_core_store::log::read_batch(
                    snapshot,
                    report.durable.generation,
                    report.durable.batch,
                )
            })
            .unwrap()
            .unwrap();
        assert_eq!(logged.events[0].arguments[0].value, secret);
        d.dispatch(&mut sink, 1010).unwrap();
        let visible = OutboxRequest {
            request_label: 0,
            ..request()
        };
        assert_eq!(submit(&mut d, public, 2, vec![visible]).accepted, 1);
        d.dispatch(&mut sink, 1020).unwrap();
        sink.record().received
    };
    let left = world(first.path(), b"/short");
    let right = world(second.path(), b"/a different private value");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].time, 1020);
    assert_eq!(left[0].bytes, b"/value");
    assert_eq!(left, right);
}

#[test]
fn chunks_and_late_replies_publish_one_labeled_event_at_end() {
    let (_dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().received.len(), 1);
    for chunk in [b"first".as_slice(), b"second"] {
        sink.reply(Frame::Chunk(chunk.to_vec()));
        let Progress::Chunk(bytes, label) = d.next_frame(id, &sink, 1030).unwrap() else {
            panic!("expected a chunk")
        };
        assert_eq!(bytes, chunk);
        assert_eq!(label.integrity, [stamp()]);
        assert_eq!(label.confidentiality, restricted().confidentiality);
        assert!(d.outbox().response(id).unwrap().is_none());
    }
    sink.reply(Frame::End(Ok(vec![])));
    assert_eq!(d.next_frame(id, &sink, 1040).unwrap(), Progress::End);
    assert_settled(
        &d,
        id,
        State::Completed,
        OutboxResponse::Ok(b"firstsecond".to_vec()),
    );
}

#[test]
fn canceling_a_reserved_request_signals_the_connector_and_keeps_its_outcome() {
    let (_dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    assert!(d.cancel(id).unwrap());
    assert!(sink.cancellation.as_ref().unwrap().is_cancelled());
    sink.reply(Frame::End(Ok(b"sent".to_vec())));
    d.next_frame(id, &sink, 1020).unwrap();
    let outcome = OutboxResponse::Ok(b"sent".to_vec());
    assert_eq!(d.outbox().egress(id, 1).unwrap().unwrap().response, outcome);
    assert_settled(&d, id, State::Completed, outcome);
}

#[test]
fn a_sink_that_never_replies_times_out_once() {
    let (_dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    d.dispatch(&mut sink, DEADLINE).unwrap();
    assert!(sink.cancellation.as_ref().unwrap().is_cancelled());
    assert_settled(
        &d,
        id,
        State::Completed,
        OutboxResponse::Error(Failure::Timeout),
    );
}

#[test]
fn closing_the_channel_before_end_records_a_failure() {
    let (_dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    sink.sender.take();
    d.next_frame(id, &sink, 1020).unwrap();
    assert_settled(
        &d,
        id,
        State::Completed,
        OutboxResponse::Error(Failure::Closed),
    );
}

#[test]
fn connector_panics_and_undecodable_responses_are_terminal_errors() {
    for (mode, reason) in [
        (Mode::Throw, Failure::Connector),
        (Mode::Malformed, Failure::Decode),
    ] {
        let (_dir, mut d, id, mut sink) = fixture();
        sink.mode = mode;
        d.dispatch(&mut sink, 1010).unwrap();
        assert_settled(&d, id, State::Completed, OutboxResponse::Error(reason));
        assert!(!d.outbox().egress(id, 1).unwrap().unwrap().retry);
    }
}

#[test]
fn retry_policy_bounds_attempts_and_preserves_each_egress() {
    let (_dir, mut d, id, mut sink) = fixture();
    d.sinks_mut().get_mut(&SINK).unwrap().max_retries = 1;
    sink.mode = Mode::Error(Failure::Closed);
    d.dispatch(&mut sink, 1010).unwrap();
    assert!(d.outbox().egress(id, 1).unwrap().unwrap().retry);
    assert!(d.outbox().response(id).unwrap().is_none());
    d.dispatch(&mut sink, 1020).unwrap();
    assert!(!d.outbox().egress(id, 2).unwrap().unwrap().retry);
    assert_settled(
        &d,
        id,
        State::Completed,
        OutboxResponse::Error(Failure::Closed),
    );
    assert_eq!(sink.record().received.len(), 2);
    assert_eq!(sink.record().effects, [id]);
}

/// The store writes the payload again when the attempt number grows.
#[test]
fn a_large_request_is_sent_again() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let retried = SinkSpec {
        max_retries: 1,
        ..spec(true)
    };
    let mut d = open(dir.path(), retried.clone());
    let mut payload = vec![b'x'; 3 << 20];
    payload[0] = b'/';
    let large = OutboxRequest {
        payload_bytes: payload,
        ..request()
    };
    let id = submit(&mut d, retried, 1, vec![large]).outbox[0].idempotency_key;
    let mut sink = TestSink::new(dir.path(), true);
    sink.mode = Mode::Error(Failure::Closed);
    d.dispatch(&mut sink, 1010).unwrap();
    sink.mode = Mode::Immediate;
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().received.len(), 2);
    let answer = OutboxResponse::Ok(b"ok".to_vec());
    assert_settled(&d, id, State::Completed, answer);
}

#[test]
fn restoring_a_pre_send_backup_recovers_egress_without_a_second_effect() {
    let dir = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(false));
    let id = enqueue(&mut d, spec(false));
    drop(d);
    copy_space(dir.path(), backup.path());
    let mut d = open(dir.path(), spec(false));
    let mut sink = TestSink::new(dir.path(), false);
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    for name in ["space.outbox", "space.ingress"] {
        fs::copy(dir.path().join(name), backup.path().join(name)).unwrap();
    }
    let mut restored = open(backup.path(), spec(false));
    restored.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().effects, [id]);
    assert_settled(
        &restored,
        id,
        State::Completed,
        OutboxResponse::Ok(b"ok".to_vec()),
    );
}

#[test]
fn a_changed_idempotency_contract_requires_a_new_request() {
    stopped(
        |d, _| d.sinks_mut().get_mut(&SINK).unwrap().idempotent = false,
        1010,
        Failure::Denied,
    );
}

#[test]
fn a_deferred_reply_at_the_deadline_cannot_publish_a_chunk() {
    let (_dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    assert_eq!(d.next_frame(id, &sink, 1020).unwrap(), Progress::Pending);
    sink.reply(Frame::Chunk(b"late".to_vec()));
    assert_eq!(d.next_frame(id, &sink, DEADLINE).unwrap(), Progress::End);
    assert_settled(
        &d,
        id,
        State::Completed,
        OutboxResponse::Error(Failure::Timeout),
    );
}

#[test]
fn a_handler_can_commit_before_the_first_dispatcher_opens() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let sinks = BTreeMap::from([(SINK, spec(true))]);
    let check = OutboxCheck {
        sinks: &sinks,
        subject: did,
    };
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let report = check
        .submit(&mut seq, vec![event(1)], BatchOptions::default(), |_, _| {
            Ok((
                EventOverlay::new(EventOutcome::Accepted(vec![])),
                vec![request()],
            ))
        })
        .unwrap();
    let id = report.outbox[0].idempotency_key;
    drop(store);
    let mut d = open(dir.path(), spec(true));
    let mut sink = TestSink::new(dir.path(), true);
    d.dispatch(&mut sink, 1010).unwrap();
    assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
}

#[test]
fn a_missing_restore_journal_does_not_allow_pending_requests_to_send() {
    let (dir, d, _id, sink) = fixture();
    drop(d);
    fs::remove_file(dir.path().join("space.outbox")).unwrap();
    let store = Store::open(dir.path().join("space")).unwrap();
    assert!(OutboxDispatcher::open(store, BTreeMap::from([(SINK, spec(true))])).is_err());
    assert!(sink.record().received.is_empty());
}

#[test]
fn the_second_check_rejects_a_payload_that_no_longer_matches_its_digest() {
    let (_dir, d, id, sink) = fixture();
    let mut altered = d.outbox().request(id).unwrap().unwrap();
    altered.payload_bytes.push(1);
    let sinks = BTreeMap::from([(SINK, spec(true))]);
    let check = OutboxCheck {
        sinks: &sinks,
        subject: did,
    };
    assert_eq!(
        check
            .verify(d.outbox().store(), &altered, 1010)
            .unwrap_err(),
        Failure::Digest
    );
    assert!(sink.record().received.is_empty());
}

#[test]
fn an_interrupted_idempotent_attempt_rechecks_authority_before_resending() {
    let (dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    let mut d = open(dir.path(), spec(true));
    d.store_mut()
        .set_member(Subject::Principal(WRITER), None)
        .unwrap();
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().received.len(), 1);
    assert_settled(
        &d,
        id,
        State::Canceled,
        OutboxResponse::Error(Failure::Denied),
    );
}

#[test]
fn a_refusal_by_another_commit_check_discards_the_outbox_entry() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let sinks = BTreeMap::from([(SINK, spec(true))]);
    let check = OutboxCheck {
        sinks: &sinks,
        subject: did,
    };
    let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
    let mut deny =
        |_: &QueuedEvent,
         _: &commonfabric_core_store::sequencer::OverlayView<'_>,
         _: &EventOverlay| Err(RefusalReason::class(ReasonClass::Guard));
    let report = check
        .submit(
            &mut seq,
            vec![event(1)],
            BatchOptions {
                check: Some(&mut deny),
                ..Default::default()
            },
            |_, _| {
                Ok((
                    EventOverlay::new(EventOutcome::Accepted(vec![])),
                    vec![request()],
                ))
            },
        )
        .unwrap();
    assert_eq!(report.refused, 1);
    assert!(d.outbox().ready().unwrap().is_empty());
}

#[test]
fn reopening_repairs_a_reservation_missing_from_the_journal() {
    let (dir, mut d, id, mut sink) = fixture();
    let journal = dir.path().join("space.outbox");
    let before = fs::read(&journal).unwrap();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    fs::write(journal, before).unwrap();
    sink.mode = Mode::Immediate;
    let mut d = open(dir.path(), spec(true));
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().effects, [id]);
    assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
}

#[test]
fn reopening_repairs_egress_missing_from_the_journal_before_a_restore() {
    let (dir, mut d, id, mut sink) = fixture();
    let journal = dir.path().join("space.outbox");
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    let reserved = fs::read(&journal).unwrap();
    let backup = tempfile::tempdir().unwrap();
    copy_space(dir.path(), backup.path());
    sink.reply(Frame::End(Ok(b"saved".to_vec())));
    d.next_frame(id, &sink, 1020).unwrap();
    drop(d);
    fs::write(&journal, reserved).unwrap();
    drop(open(dir.path(), spec(true)));
    fs::copy(journal, backup.path().join("space.outbox")).unwrap();
    let mut restored = open(backup.path(), spec(true));
    restored.dispatch(&mut sink, 1030).unwrap();
    assert_eq!(sink.record().received.len(), 1);
    assert_settled(
        &restored,
        id,
        State::Completed,
        OutboxResponse::Ok(b"saved".to_vec()),
    );
}

#[test]
fn a_stream_cannot_exceed_the_declared_response_size_across_frames() {
    let refused = || OutboxResponse::Error(Failure::Decode);
    let ok = |text: &str| OutboxResponse::Ok(text.into());
    // Each case sends two chunks at most, and then an end frame unless the last
    // chunk is refused.
    for (complete_end_frame, chunks, end, expected) in [
        (false, vec!["ab"], Some("cd"), ok("abcd")),
        (false, vec!["abc"], Some("de"), refused()),
        (false, vec!["abc", "de"], None, refused()),
        (true, vec!["ab", "cd"], Some("abcd"), ok("abcd")),
        (true, vec!["ab"], Some("abcde"), refused()),
        (true, vec!["abc", "de"], None, refused()),
    ] {
        let (_dir, mut d, id, mut sink) = fixture();
        d.sinks_mut().get_mut(&SINK).unwrap().max_response_bytes = 4;
        sink.mode = Mode::Deferred;
        sink.complete_end_frame = complete_end_frame;
        d.dispatch(&mut sink, 1010).unwrap();
        for (index, chunk) in chunks.iter().enumerate() {
            sink.reply(Frame::Chunk(chunk.as_bytes().to_vec()));
            let progress = d.next_frame(id, &sink, 1020).unwrap();
            if end.is_none() && index + 1 == chunks.len() {
                assert_eq!(progress, Progress::End);
            } else {
                assert!(matches!(progress, Progress::Chunk(..)), "{chunk}");
            }
        }
        if let Some(end) = end {
            sink.reply(Frame::End(Ok(end.into())));
            assert_eq!(d.next_frame(id, &sink, 1030).unwrap(), Progress::End);
        }
        assert!(sink.cancellation.as_ref().unwrap().is_cancelled());
        assert_settled(&d, id, State::Completed, expected);
    }
}

#[test]
fn the_request_key_is_scoped_to_the_space_ingress_site_and_ordinal() {
    let (_dir, d, id, _sink) = fixture();
    let mint = d.outbox().store().space_identity().unwrap();
    assert_eq!(id, idempotency_key(&mint, 1, SITE, 0));
    assert_ne!(id, idempotency_key(&mint, 2, SITE, 0));
    assert_ne!(id, idempotency_key(&mint, 1, SiteId([0; 32]), 0));
    assert_ne!(id, idempotency_key(&mint, 1, SITE, 1));
    let other = commonfabric_core_ir::identity::SpaceIdentity::new(&[0; 32]);
    assert_ne!(id, idempotency_key(&other, 1, SITE, 0));
}
