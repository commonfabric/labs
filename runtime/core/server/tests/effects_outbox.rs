//! Exercises the effect boundary against a file-backed sink across process exits.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, exit},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Wake, Waker},
    time::Duration,
};

use commonfabric_core_exec::outbox::{
    Failure, OutboxCheck, OutboxRequest, OutboxResponse, RequestId, SinkId, SinkSpec, State,
    idempotency_key, reconciliation,
};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, IntegrityPattern, Label, Recipient, make_principal,
};
use commonfabric_core_server::{
    auth::did,
    connectors::{Connector, Delivery, Frame, OutboxDispatcher, Progress, Registry, Reply},
};
use commonfabric_core_store::{
    binding::{self, Store},
    events::{
        Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId, pending_internal,
    },
    labels::LabelStore,
    log::{EventOutcome, RefusalReason},
    members::{Role, Subject},
    outbox::Attempt,
    schema::outcome::ReasonClass,
    sequencer::{BatchLimits, BatchOptions, BatchReport, EventOverlay, QueuedEvent, Sequencer},
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, Sender};
use tokio_util::sync::CancellationToken;

const OWNER: PrincipalId = PrincipalId([1; 32]);
const WRITER: PrincipalId = PrincipalId([2; 32]);
const SINK: SinkId = [3; 32];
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
    /// Deferred, with a response that has arrived.
    Arrived,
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
            Mode::Arrived => {
                let (tx, rx) = mpsc::channel(1);
                tx.try_send(Frame::End(Ok(b"ok".to_vec()))).unwrap();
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

/// The label of a value that only this person may read.
fn private(reader: PrincipalId) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(did(&reader.0))]],
        ..Default::default()
    }
}

fn restricted() -> Label {
    private(WRITER)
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
        integrity: vec![stamp()],
        repeatable: true,
        idempotent,
        max_retries: 0,
        max_requests: 64,
        max_response_bytes: 4096,
        recipient: Recipient::Service,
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
            assert_eq!(tx.intern_class(private(OWNER))?, 3);
            Ok(())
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
        person: WRITER,
        site: SITE,
        ordinal: 0,
        payload_bytes: b"/value".to_vec(),
        replay_key: vec![],
        request_label: 2,
        expires_at_ms: DEADLINE,
        response_role: None,
        response_plan: None,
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
        provenance: None,
    }
}

fn submit(
    d: &mut OutboxDispatcher,
    spec: SinkSpec,
    ingress: u64,
    requests: Vec<OutboxRequest>,
) -> BatchReport {
    let sinks = BTreeMap::from([(SINK, spec)]);
    let check = OutboxCheck { sinks: &sinks };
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
fn the_commit_refuses_the_whole_overlay_for_a_value_that_the_person_may_not_send() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let everyone = Some(Role::Reader);
    d.store_mut()
        .set_member(Subject::Everyone, everyone)
        .unwrap();
    let mut sink = TestSink::new(dir.path(), true);
    // The person may not read the first value, and may not publish the second.
    let refused = [(1, Recipient::Service, 3), (2, Recipient::Everyone, 2)];
    for (ingress, recipient, request_label) in refused {
        let visible = OutboxRequest {
            request_label: 0,
            ordinal: 1,
            ..request()
        };
        let hidden = OutboxRequest {
            request_label,
            ..request()
        };
        let sent_to = SinkSpec {
            recipient,
            ..spec(true)
        };
        let report = submit(&mut d, sent_to, ingress, vec![visible, hidden]);
        assert_eq!(report.refused, 1);
        assert_eq!(report.outcomes[0].1, EventOutcome::Refused(private_write()));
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
fn a_service_that_everyone_reads_from_now_on_stops_dispatch() {
    stopped(
        |d, _| {
            d.store_mut()
                .set_member(Subject::Everyone, Some(Role::Reader))
                .unwrap();
            d.sinks_mut().get_mut(&SINK).unwrap().recipient = Recipient::Everyone;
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
        Failure::Canceled,
    );
}

#[test]
fn a_personal_answer_needs_read_access_again_after_restart() {
    for access in [Some(Role::Reader), None] {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path());
        let mut d = open(dir.path(), spec(true));
        let ask = OutboxRequest {
            response_role: Some(Role::Reader),
            ..request()
        };
        let id = submit(&mut d, spec(true), 1, vec![ask]).outbox[0].idempotency_key;
        d.store_mut()
            .set_member(Subject::Principal(WRITER), access)
            .unwrap();
        drop(d);
        let mut d = open(dir.path(), spec(true));
        let mut sink = TestSink::new(dir.path(), true);
        d.dispatch(&mut sink, 1010).unwrap();
        assert_eq!(sink.record().received.len(), usize::from(access.is_some()));
        if access.is_some() {
            assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
        } else {
            assert_settled(
                &d,
                id,
                State::Canceled,
                OutboxResponse::Error(Failure::Canceled),
            );
        }
    }
}

#[test]
fn expiry_stops_dispatch_at_the_deadline() {
    let (_dir, d, id, _sink) = fixture();
    let request = d.outbox().request(id).unwrap().unwrap();
    let sinks = BTreeMap::from([(SINK, spec(true))]);
    let check = OutboxCheck { sinks: &sinks };
    let result = check
        .verify_event(d.outbox().store(), &request, DEADLINE)
        .unwrap();
    assert!(
        matches!(result, Err(reason) if reason.class() == commonfabric_core_store::schema::outcome::ReasonClass::Guard)
    );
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
        None,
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
            .ok_or(private_write())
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
    copy(from, to, &["space", "space-wal", "space.members"]);
    copy(from, to, &JOURNAL);
}

/// The checkpoint of the restore journal and its entries.
const JOURNAL: [&str; 2] = ["space.outbox", "space.entries"];

/// Makes the files in `to` the same as in `from`, and removes one that is
/// not there.
fn copy(from: &Path, to: &Path, names: &[&str]) {
    for name in names {
        if from.join(name).exists() {
            fs::copy(from.join(name), to.join(name)).unwrap();
        } else if to.join(name).exists() {
            fs::remove_file(to.join(name)).unwrap();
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
        let mut d = open(dir, spec(true));
        let mut sink = TestSink::new(dir, true);
        let mut private_event = event(1);
        private_event
            .arguments
            .push(commonfabric_core_store::log::LoggedArgument {
                value: secret.to_vec(),
                label: 3,
            });
        let sinks = BTreeMap::from([(SINK, spec(true))]);
        let check = OutboxCheck { sinks: &sinks };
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
        assert_eq!(submit(&mut d, spec(true), 2, vec![visible]).accepted, 1);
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

/// The chunks in front of the end frame are read as well.
#[test]
fn a_response_that_arrived_counts_after_its_deadline() {
    for (complete_end_frame, end) in [(false, "llo"), (true, "hello")] {
        let (_dir, mut d, id, mut sink) = fixture();
        sink.mode = Mode::Deferred;
        sink.complete_end_frame = complete_end_frame;
        d.dispatch(&mut sink, 1010).unwrap();
        sink.reply(Frame::Chunk(b"he".to_vec()));
        sink.reply(Frame::End(Ok(end.into())));
        d.dispatch(&mut sink, DEADLINE).unwrap();
        assert_settled(&d, id, State::Completed, OutboxResponse::Ok("hello".into()));
    }
}

/// EFFECT-83. Each is several durable writes, and other events of the space
/// wait until they are done.
#[tokio::test]
async fn a_turn_without_time_sends_one_request_and_records_one_response() {
    #[derive(Default)]
    struct Woken(AtomicBool);
    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    for registered in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path());
        let mut d = open(dir.path(), spec(true));
        let request = |ordinal| OutboxRequest {
            ordinal,
            ..request()
        };
        submit(&mut d, spec(true), 1, (0..3).map(request).collect());
        // Without a service a request ends when it expires.
        let now = if registered { 1010 } else { DEADLINE };
        let mut registry = Registry::default();
        if registered {
            let mut sink = TestSink::new(dir.path(), true);
            sink.mode = Mode::Arrived;
            registry
                .register("service", Duration::from_secs(60), spec(true), sink)
                .unwrap();
        }
        let woken = Arc::new(Woken::default());
        let waker = Waker::from(woken.clone());
        for done in 1..=3 {
            woken.0.store(false, Ordering::Relaxed);
            d.drive([0; 32], &registry, now, &waker, Duration::ZERO)
                .unwrap();
            let sent = TestSink::new(dir.path(), true).record().received.len();
            assert_eq!(sent, if registered { done } else { 0 });
            assert_eq!(d.outbox().ready().unwrap().len(), 3 - done);
            assert!(done == 3 || woken.0.load(Ordering::Relaxed));
        }
    }
}

/// The operator can bring back a service that this server no longer has.
#[tokio::test]
async fn a_request_waits_for_its_service_until_it_expires() {
    for (sent, back) in [(false, true), (true, true), (false, false), (true, false)] {
        let (dir, mut d, id, mut sink) = fixture();
        if sent {
            sink.mode = Mode::Deferred;
            d.dispatch(&mut sink, 1010).unwrap();
        }
        drop(d);
        let store = Store::open(dir.path().join("space")).unwrap();
        let mut d = OutboxDispatcher::open(store, BTreeMap::new()).unwrap();
        let drive = |d: &mut OutboxDispatcher, now| {
            let registry = Registry::default();
            let driven = d.drive([0; 32], &registry, now, Waker::noop(), Duration::ZERO);
            assert_eq!(driven.unwrap(), (None, false));
        };
        drive(&mut d, DEADLINE - 1);
        assert_eq!(d.outbox().ready().unwrap(), [id]);
        if back {
            drop(d);
            let mut d = open(dir.path(), spec(true));
            sink.mode = Mode::Immediate;
            d.dispatch(&mut sink, DEADLINE - 1).unwrap();
            assert_eq!(sink.record().effects, [id]);
            let answer = OutboxResponse::Ok(b"ok".to_vec());
            assert_settled(&d, id, State::Completed, answer);
            continue;
        }
        drive(&mut d, DEADLINE);
        // The page of a request that was never sent asks again.
        let (state, reason) = match sent {
            true => (State::Expired, Failure::Expired),
            false => (State::Canceled, Failure::Canceled),
        };
        assert_settled(&d, id, state, OutboxResponse::Error(reason));
    }
}

/// A turn records the timeout of one request and still sends another one.
#[tokio::test]
async fn a_timeout_does_not_take_the_turn_of_a_waiting_request() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let mut sink = TestSink::new(dir.path(), true);
    sink.mode = Mode::Deferred;
    let mut registry = Registry::default();
    registry
        .register("service", Duration::from_secs(60), spec(true), sink)
        .unwrap();
    for (ingress, now) in [(1, 1010), (2, DEADLINE)] {
        let request = OutboxRequest {
            expires_at_ms: DEADLINE + 1000 * (ingress as i64 - 1),
            ..request()
        };
        submit(&mut d, spec(true), ingress, vec![request]);
        let (_, unsent) = d
            .drive([0; 32], &registry, now, Waker::noop(), Duration::ZERO)
            .unwrap();
        assert!(!unsent);
        let sent = TestSink::new(dir.path(), true).record().received.len();
        assert_eq!(sent, ingress as usize);
    }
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

/// The operator can say between two attempts that the service does not recognize
/// a repeated request.
#[test]
fn a_failed_request_is_not_repeated_for_a_service_that_stopped_recognizing_repeats() {
    let (_dir, mut d, id, mut sink) = fixture();
    d.sinks_mut().get_mut(&SINK).unwrap().max_retries = 1;
    sink.mode = Mode::Error(Failure::Closed);
    d.dispatch(&mut sink, 1010).unwrap();
    assert!(d.outbox().egress(id, 1).unwrap().unwrap().retry);
    d.sinks_mut().get_mut(&SINK).unwrap().idempotent = false;
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().received.len(), 1);
    let response = OutboxResponse::Error(Failure::Destination);
    assert_settled(&d, id, State::Canceled, response);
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
    copy(dir.path(), backup.path(), &["space.ingress"]);
    copy(dir.path(), backup.path(), &JOURNAL);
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
fn a_waiting_request_is_sent_once_to_a_service_that_stopped_recognizing_repeats() {
    let (dir, mut d, id, mut sink) = fixture();
    d.sinks_mut().get_mut(&SINK).unwrap().idempotent = false;
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    let mut d = open(dir.path(), spec(false));
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().received.len(), 1);
    assert_settled(&d, id, State::Fenced, OutboxResponse::Unknown);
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
    let check = OutboxCheck { sinks: &sinks };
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
    let check = OutboxCheck { sinks: &sinks };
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
        OutboxResponse::Error(Failure::Canceled),
    );
}

#[test]
fn a_refusal_by_another_commit_check_discards_the_outbox_entry() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let sinks = BTreeMap::from([(SINK, spec(true))]);
    let check = OutboxCheck { sinks: &sinks };
    let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
    let mut deny =
        |_: &QueuedEvent,
         _: &commonfabric_core_store::sequencer::OverlayView<'_>,
         _: &EventOverlay| Err(RefusalReason::from(ReasonClass::Guard));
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

/// The batch commits without an event that does not fit into the log, and
/// without its requests. The events before it keep theirs.
#[test]
fn an_event_that_does_not_fit_takes_only_its_own_requests_with_it() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(true));
    let sinks = BTreeMap::from([(SINK, spec(true))]);
    let check = OutboxCheck { sinks: &sinks };
    let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
    let report = check
        .submit(
            &mut seq,
            vec![event(1), event(2)],
            BatchOptions {
                coarse_time_ms: 1000,
                ..Default::default()
            },
            |event, _| {
                let large = (0..=binding::COMMIT_PAGES as u64 / 256).map(|ordinal| OutboxRequest {
                    ordinal,
                    payload_bytes: [b"/".as_slice(), &[b'a'; 1024 * 1024]].concat(),
                    ..request()
                });
                Ok((
                    EventOverlay::new(EventOutcome::Accepted(vec![])),
                    if event.ingress == 1 {
                        vec![request()]
                    } else {
                        large.collect()
                    },
                ))
            },
        )
        .unwrap();
    assert_eq!(
        report.outcomes[1].1,
        EventOutcome::Refused(RefusalReason::CommitPages)
    );
    let [entry] = report.outbox.as_slice() else {
        panic!("{} requests", report.outbox.len());
    };
    assert_eq!(d.outbox().ready().unwrap(), [entry.idempotency_key]);
}

#[test]
fn reopening_repairs_a_reservation_missing_from_the_journal() {
    let (dir, mut d, id, mut sink) = fixture();
    let before = tempfile::tempdir().unwrap();
    copy(dir.path(), before.path(), &JOURNAL);
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    copy(before.path(), dir.path(), &JOURNAL);
    sink.mode = Mode::Immediate;
    let mut d = open(dir.path(), spec(true));
    d.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().effects, [id]);
    assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
}

#[test]
fn reopening_repairs_egress_missing_from_the_journal_before_a_restore() {
    let (dir, mut d, id, mut sink) = fixture();
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    let backup = tempfile::tempdir().unwrap();
    copy_space(dir.path(), backup.path());
    sink.reply(Frame::End(Ok(b"saved".to_vec())));
    d.next_frame(id, &sink, 1020).unwrap();
    drop(d);
    copy(backup.path(), dir.path(), &JOURNAL);
    drop(open(dir.path(), spec(true)));
    copy(dir.path(), backup.path(), &JOURNAL);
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

/// The journal is newer than the database that a restore puts back, and the
/// attempt has no end: the server stopped after the send.
#[test]
fn restoring_a_pre_send_backup_fences_an_attempt_without_an_end() {
    let dir = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(false));
    let id = enqueue(&mut d, spec(false));
    drop(d);
    copy_space(dir.path(), backup.path());
    let mut d = open(dir.path(), spec(false));
    let mut sink = TestSink::new(dir.path(), false);
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    copy(dir.path(), backup.path(), &["space.ingress"]);
    copy(dir.path(), backup.path(), &JOURNAL);
    let mut restored = open(backup.path(), spec(false));
    restored.dispatch(&mut sink, 1020).unwrap();
    assert_eq!(sink.record().effects, [id]);
    assert_settled(&restored, id, State::Fenced, OutboxResponse::Unknown);
}

/// How many attempts and ends the entries hold, the size of the largest
/// record, and the two numbers that the checkpoint expects.
fn journaled(dir: &Path) -> ([u64; 3], [u64; 2]) {
    let [checkpoint, entries] = JOURNAL.map(|name| dir.join(name));
    let state: serde_json::Value = serde_json::from_slice(&fs::read(checkpoint).unwrap()).unwrap();
    let log = rusqlite::Connection::open(entries).unwrap();
    let rows = log
        .query_row(
            "SELECT count(*),coalesce(sum(terminal),0),coalesce(max(length(record)),0)
             FROM dispatch",
            [],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
        )
        .unwrap();
    let counts = ["attempts", "ended"].map(|kind| state["rows"][kind].as_u64().unwrap());
    (rows, counts)
}

/// A request that cannot be repeated was sent, and the entries that say so
/// are gone. The space still knows it, unless it was rolled back as well.
#[test]
fn a_journal_without_an_attempt_that_it_counted_gets_it_back_or_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(false));
    let id = enqueue(&mut d, spec(false));
    drop(d);
    copy_space(dir.path(), backup.path());
    let mut d = open(dir.path(), spec(false));
    let mut sink = TestSink::new(dir.path(), false);
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    let entries = dir.path().join("space.entries");
    fs::remove_file(&entries).unwrap();

    let mut d = open(dir.path(), spec(false));
    d.dispatch(&mut sink, 1020).unwrap();
    assert_settled(&d, id, State::Fenced, OutboxResponse::Unknown);
    drop(d);
    let (rows, counts) = journaled(dir.path());
    assert_eq!((rows[0], rows[1], counts), (1, 0, [1, 0]));

    let database = ["space", "space-wal", "space.members"];
    copy(backup.path(), dir.path(), &database);
    fs::remove_file(&entries).unwrap();
    for _ in 0..2 {
        let store = Store::open(dir.path().join("space")).unwrap();
        let Err(error) = OutboxDispatcher::open(store, BTreeMap::from([(SINK, spec(false))]))
        else {
            panic!("the request could go out a second time");
        };
        assert!(error.to_string().contains("lost records"), "{error}");
    }
    assert_eq!(sink.record().effects, [id]);
}

/// The requests are finished, so no dispatcher looks at them again.
#[test]
fn the_space_gives_back_the_answers_that_its_journal_lost() {
    for old in [false, true] {
        let (dir, mut d, id, mut sink) = fixture();
        let files = JOURNAL.map(|name| dir.path().join(name));
        let before = files.each_ref().map(|file| fs::read(file).ok());
        d.dispatch(&mut sink, 1010).unwrap();
        drop(d);
        fs::remove_file(&files[1]).unwrap();
        if old {
            // Both files are from before the request left, and agree.
            for (file, bytes) in files.iter().zip(before) {
                if let Some(bytes) = bytes {
                    fs::write(file, bytes).unwrap();
                }
            }
        }
        for _ in 0..2 {
            let d = open(dir.path(), spec(true));
            assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
            drop(d);
            let (rows, counts) = journaled(dir.path());
            assert_eq!((rows[0], rows[1], counts), (1, 1, [1, 1]), "old {old}");
        }
        assert_eq!(sink.record().received.len(), 1);
    }
}

/// A stop in the middle of a write leaves SQLite's rollback journal beside a
/// changed file, or a log that ends in the middle of a commit.
#[test]
fn a_write_of_the_entries_that_a_stop_cut_is_made_good() {
    for mode in ["delete", "wal"] {
        let dir = tempfile::tempdir().unwrap();
        let stopped = tempfile::tempdir().unwrap();
        setup(dir.path());
        let mut d = open(dir.path(), spec(true));
        let id = enqueue(&mut d, spec(true));
        let entries = dir.path().join("space.entries");
        // While this connection is open, the log keeps its commits.
        let keeper = rusqlite::Connection::open(&entries).unwrap();
        keeper.pragma_update(None, "journal_mode", mode).unwrap();
        // The connection opens the log with its first read.
        keeper
            .query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))
            .unwrap();
        d.dispatch(&mut TestSink::new(dir.path(), true), 1010)
            .unwrap();
        drop(d);
        let whole = fs::read(&entries).unwrap();
        if mode == "delete" {
            // One page of memory makes SQLite write before the commit.
            keeper
                .execute_batch(
                    "PRAGMA cache_size=1; BEGIN IMMEDIATE;
                     UPDATE dispatch SET record=zeroblob(200000)",
                )
                .unwrap();
            assert_ne!(fs::read(&entries).unwrap(), whole);
        }
        copy_space(dir.path(), stopped.path());
        copy(dir.path(), stopped.path(), &["space.ingress"]);
        let beside = ["space.entries-journal", "space.entries-wal"];
        copy(dir.path(), stopped.path(), &beside);
        if mode == "wal" {
            let log = stopped.path().join(beside[1]);
            let size = fs::metadata(&log).unwrap().len();
            let file = fs::File::options().write(true).open(&log).unwrap();
            file.set_len(size - 100).unwrap();
            assert_eq!(journaled(stopped.path()).0[1], 0, "the end is lost");
        } else {
            assert!(stopped.path().join(beside[0]).exists());
        }

        let d = open(stopped.path(), spec(true));
        assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
        drop(d);
        let (rows, counts) = journaled(stopped.path());
        assert_eq!((rows[0], rows[1], counts), (1, 1, [1, 1]), "{mode}");
        assert!(rows[2] < 1000, "{mode}: {rows:?}");
    }
}

/// Such a file has a reservation beside its end, and the checkpoint does not
/// count the rows.
#[test]
fn a_journal_of_an_earlier_version_opens_and_goes_on() {
    let (dir, mut d, id, mut sink) = fixture();
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    let [checkpoint, entries] = JOURNAL.map(|name| dir.path().join(name));
    let log = rusqlite::Connection::open(entries).unwrap();
    let ended: Vec<u8> = log
        .query_row("SELECT record FROM dispatch", [], |r| r.get(0))
        .unwrap();
    let mut reserved: Attempt = rmp_serde::from_slice(&ended).unwrap();
    assert!(reserved.egress.take().is_some());
    log.execute_batch("DROP INDEX unanswered").unwrap();
    log.execute(
        "INSERT INTO dispatch SELECT id,attempt,0,? FROM dispatch",
        [rmp_serde::to_vec_named(&reserved).unwrap()],
    )
    .unwrap();
    drop(log);
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&checkpoint).unwrap()).unwrap();
    let state = state.as_object_mut().unwrap();
    assert!(state.remove("rows").is_some());
    state.insert("attempts".into(), serde_json::json!([]));
    state.insert("retry_ingresses".into(), serde_json::json!([]));
    fs::write(&checkpoint, serde_json::to_vec(state).unwrap()).unwrap();

    let mut d = open(dir.path(), spec(true));
    assert_settled(&d, id, State::Completed, OutboxResponse::Ok(b"ok".to_vec()));
    let next = submit(
        &mut d,
        spec(true),
        2,
        vec![OutboxRequest {
            ordinal: 1,
            ..request()
        }],
    );
    d.dispatch(&mut sink, 1020).unwrap();
    drop(d);
    let d = open(dir.path(), spec(true));
    for id in [id, next.outbox[0].idempotency_key] {
        let state = d.outbox().request(id).unwrap().unwrap().state;
        assert_eq!(state, State::Completed);
    }
    drop(d);
    let (rows, counts) = journaled(dir.path());
    assert_eq!((rows[0], rows[1], counts), (3, 2, [2, 2]));
    assert_eq!(sink.record().received.len(), 2);
}

/// Answers each request at once with a page.
struct Page(usize);

impl Connector for Page {
    fn sink_id(&self) -> SinkId {
        SINK
    }
    fn accepts(&self, _: &[u8]) -> bool {
        true
    }
    fn send(&mut self, _: Delivery<'_>) -> Reply {
        Reply::Immediate(Ok(vec![0xaa; self.0]))
    }
    fn decodes(&self, _: &[u8]) -> bool {
        true
    }
}

#[test]
fn the_journal_keeps_one_row_per_attempt_and_no_answer_in_the_checkpoint() {
    const BODY: usize = 20_000;
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let sink = SinkSpec {
        max_response_bytes: BODY,
        ..spec(true)
    };
    let mut d = open(dir.path(), sink.clone());
    let requests = (0..20).map(|ordinal| OutboxRequest {
        ordinal,
        ..request()
    });
    submit(&mut d, sink, 1, requests.collect());
    d.dispatch(&mut Page(BODY), 1010).unwrap();
    drop(d);
    // Twenty attempts add only a digit to each count.
    let checkpoint = fs::metadata(dir.path().join(JOURNAL[0])).unwrap();
    assert!(checkpoint.len() < 400);
    let ([rows, ended, size], counts) = journaled(dir.path());
    assert_eq!(([rows, ended], counts), ([20, 20], [20, 20]));
    assert!((BODY as u64..BODY as u64 + 1000).contains(&size), "{size}");
}

/// How many rows a sweep left, and whether it stopped at its limit.
fn swept(dir: &Path, d: &OutboxDispatcher, before: i64) -> (u64, bool) {
    let more = d.sweep_journal(before).unwrap();
    (journaled(dir).0[0], more)
}

/// The request was sent, and only the journal knew it beside the space that is
/// gone (SERVER-48).
#[test]
fn a_restored_request_that_the_journal_no_longer_holds_ends_as_expired() {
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
    let entries = dir.path().join(JOURNAL[1]);
    let before = fs::read(&entries).unwrap();
    assert_eq!(swept(dir.path(), &d, DEADLINE - 1), (1, false));
    assert_eq!(swept(dir.path(), &d, DEADLINE), (0, false));
    drop(d);
    // A stop after the checkpoint leaves the entries as they were.
    fs::write(&entries, before).unwrap();
    let d = open(dir.path(), spec(false));
    assert_eq!(swept(dir.path(), &d, DEADLINE), (0, false));
    drop(d);

    // The space still holds the attempt and does not write it back.
    let d = open(dir.path(), spec(false));
    let answer = OutboxResponse::Ok(b"ok".to_vec());
    assert_settled(&d, id, State::Completed, answer);
    drop(d);
    let (rows, counts) = journaled(dir.path());
    assert_eq!((rows[0], counts), (0, [0, 0]));

    copy(dir.path(), backup.path(), &["space.ingress"]);
    copy(dir.path(), backup.path(), &JOURNAL);
    let mut restored = open(backup.path(), spec(false));
    restored.dispatch(&mut sink, DEADLINE).unwrap();
    assert_eq!(sink.record().effects, [id]);
    let expired = OutboxResponse::Error(Failure::Expired);
    assert_settled(&restored, id, State::Expired, expired);
}

/// The first request is swept and the second is lost.
#[test]
fn a_swept_journal_still_notices_a_lost_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    setup(dir.path());
    let mut d = open(dir.path(), spec(false));
    let requests = [DEADLINE, 2 * DEADLINE].map(|expires_at_ms| OutboxRequest {
        ordinal: expires_at_ms as u64,
        expires_at_ms,
        ..request()
    });
    submit(&mut d, spec(false), 1, requests.into());
    drop(d);
    copy_space(dir.path(), backup.path());
    let mut d = open(dir.path(), spec(false));
    let mut sink = TestSink::new(dir.path(), false);
    d.dispatch(&mut sink, 1010).unwrap();
    assert_eq!(swept(dir.path(), &d, DEADLINE), (1, false));
    drop(d);

    let database = ["space", "space-wal", "space.members"];
    copy(backup.path(), dir.path(), &database);
    drop(open(dir.path(), spec(false)));
    copy(backup.path(), dir.path(), &database);
    fs::remove_file(dir.path().join(JOURNAL[1])).unwrap();
    let store = Store::open(dir.path().join("space")).unwrap();
    let Err(error) = OutboxDispatcher::open(store, BTreeMap::from([(SINK, spec(false))])) else {
        panic!("the second request could go out again");
    };
    assert!(error.to_string().contains("lost records"), "{error}");
}

/// After a sweep and a second request, the entries are lost, or both files are
/// from before that request.
#[test]
fn a_space_gives_its_journal_back_only_what_no_sweep_removed() {
    for old in [false, true] {
        let (dir, mut d, _, mut sink) = fixture();
        d.dispatch(&mut sink, 1010).unwrap();
        assert_eq!(swept(dir.path(), &d, DEADLINE), (0, false));
        let files = JOURNAL.map(|name| dir.path().join(name));
        let before = files.each_ref().map(|file| fs::read(file).unwrap());
        let later = OutboxRequest {
            ordinal: 1,
            expires_at_ms: 2 * DEADLINE,
            ..request()
        };
        submit(&mut d, spec(true), 2, vec![later]);
        d.dispatch(&mut sink, 1020).unwrap();
        drop(d);
        fs::remove_file(&files[1]).unwrap();
        if old {
            for (file, bytes) in files.iter().zip(before) {
                fs::write(file, bytes).unwrap();
            }
        }
        drop(open(dir.path(), spec(true)));
        assert_eq!(journaled(dir.path()).0[0], 1, "old {old}");
    }
}

#[test]
fn a_sweep_removes_each_attempt_of_a_request_that_is_over_and_shrinks_the_file() {
    const BODY: usize = 20_000;
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let spec = SinkSpec {
        max_response_bytes: BODY,
        max_retries: 1,
        ..spec(true)
    };
    let mut d = open(dir.path(), spec.clone());
    let numbered = |ordinal| OutboxRequest {
        ordinal,
        ..request()
    };
    submit(&mut d, spec.clone(), 1, (0..20).map(numbered).collect());
    d.dispatch(&mut Page(BODY), 1010).unwrap();
    // One request takes two attempts, and the last one gets no answer.
    let mut sink = TestSink::new(dir.path(), true);
    submit(&mut d, spec.clone(), 2, vec![numbered(20)]);
    sink.mode = Mode::Error(Failure::Closed);
    d.dispatch(&mut sink, 1020).unwrap();
    sink.mode = Mode::Immediate;
    d.dispatch(&mut sink, 1030).unwrap();
    submit(&mut d, spec, 3, vec![numbered(21)]);
    sink.mode = Mode::Deferred;
    d.dispatch(&mut sink, 1040).unwrap();
    // The space was restored and does not hold this request.
    let [checkpoint, entries] = JOURNAL.map(|name| dir.path().join(name));
    let unknown: RequestId = [9; 32];
    rusqlite::Connection::open(&entries)
        .unwrap()
        .execute(
            "INSERT INTO dispatch SELECT ?,1,1,record FROM dispatch LIMIT 1",
            [rmp_serde::to_vec_named(&unknown).unwrap()],
        )
        .unwrap();
    assert_eq!(journaled(dir.path()).0[0], 24);
    assert!(fs::metadata(&entries).unwrap().len() > 20 * BODY as u64);

    assert_eq!(swept(dir.path(), &d, DEADLINE), (2, false));
    assert!(fs::metadata(&entries).unwrap().len() < 6 * BODY as u64);
    let state: serde_json::Value = serde_json::from_slice(&fs::read(checkpoint).unwrap()).unwrap();
    assert_eq!(state["swept"], DEADLINE);
    // The row of the unknown request was added past the count.
    let counted = ["attempts", "ended"].map(|kind| state["rows"][kind].as_u64());
    assert_eq!(counted, [Some(1), Some(0)]);
}

#[test]
fn a_sweep_stops_at_a_hundred_requests_or_4_mebibytes() {
    let (dir, mut d, _, mut sink) = fixture();
    d.dispatch(&mut sink, 1010).unwrap();
    drop(d);
    let mut space = rusqlite::Connection::open(dir.path().join("space")).unwrap();
    let mut log = rusqlite::Connection::open(dir.path().join(JOURNAL[1])).unwrap();
    let (space_tx, log_tx) = (space.transaction().unwrap(), log.transaction().unwrap());
    for n in 1..=120u32 {
        let mut id: RequestId = [0; 32];
        id[..4].copy_from_slice(&n.to_le_bytes());
        let columns = "batch,sink,payload,digest,label,principal,expires_at_ms,state,
            enqueued_at_ms,repeatable,binding,attempt";
        let copy = format!(
            "INSERT INTO outbox(idempotency_key,{columns}) SELECT ?,{columns} FROM outbox LIMIT 1"
        );
        space_tx.execute(&copy, [id]).unwrap();
        log_tx
            .execute(
                "INSERT INTO dispatch SELECT ?,1,1,record FROM dispatch LIMIT 1",
                [rmp_serde::to_vec_named(&id).unwrap()],
            )
            .unwrap();
    }
    space_tx.commit().unwrap();
    log_tx.commit().unwrap();
    drop((space, log));
    let d = open(dir.path(), spec(true));
    assert_eq!(swept(dir.path(), &d, DEADLINE), (21, true));
    let log = rusqlite::Connection::open(dir.path().join(JOURNAL[1])).unwrap();
    // The second attempts lie after every first one.
    let large = "INSERT INTO dispatch
        SELECT id,2,1,zeroblob(3<<20) FROM dispatch ORDER BY rowid LIMIT 3";
    assert_eq!(log.execute(large, []).unwrap(), 3);
    drop(log);
    assert_eq!(swept(dir.path(), &d, DEADLINE), (20, true));
    assert_eq!(swept(dir.path(), &d, DEADLINE), (0, false));
}

fn private_write() -> commonfabric_core_store::log::RefusalReason {
    let private = commonfabric_core_kernel::Label {
        confidentiality: vec![vec![]],
        ..Default::default()
    };
    let reason = commonfabric_core_store::schema::outcome::Reason::check_bound(
        Some(&private),
        &Default::default(),
    )
    .unwrap()
    .unwrap();
    commonfabric_core_store::log::RefusalReason::Denied(reason)
}
