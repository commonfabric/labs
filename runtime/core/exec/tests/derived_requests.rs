#![cfg(not(target_arch = "wasm32"))]

#[path = "support/compiler.rs"]
mod compiler;

use std::{collections::BTreeMap, fs, path::PathBuf, sync::OnceLock};

use commonfabric_core_exec::{
    demand::Consumer,
    outbox::{
        Failure, OutboxCheck, OutboxResponse, Recipient, RequestId, SinkSpec, State, derived::*,
    },
};
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::plan::{
    Constant, ExecutablePlan, Literal, decode_hashed_executable, executable_hash,
};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, IntegrityPattern, Label, make_principal,
};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::{AdmissionConfig, EventAdmission, EventTarget, PrincipalId, pending_internal},
    labels::LabelStore,
    members::{Role, Subject},
    outbox::{Egress, Outbox, Request},
    schema::Value,
    sequencer::{BatchReport, QueuedEvent},
};

const INSTANCE: [u8; 32] = [5; 32];
const SINK: [u8; 32] = [6; 32];
const WRITER: PrincipalId = PrincipalId([1; 32]);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "derived-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn plan() -> &'static [u8] {
    static PLAN: OnceLock<Vec<u8>> = OnceLock::new();
    PLAN.get_or_init(|| {
        compiler::compile(
            r#"import {embed, pattern, type PerSpace} from "@commonfabric/pattern-language";
            interface Input { query: PerSpace<string> }
            export const Search=pattern<Input,{ waiting:boolean }>(s=>{
                const answer=embed({sink:"encoder",text:s.query,freshness_interval_ms:60000});
                return {waiting:answer.pending};
            });"#,
        )
        .plan_bytes
    })
}

fn demand(id: u8) -> Demand {
    Demand {
        consumer: Consumer::Subscription {
            session: id.into(),
            id: 1,
        },
        row: [0; 32],
    }
}
fn clearance(id: u8, now: u64) -> Clearance {
    Clearance::new(
        &make_principal(now / 1000, &[user(id)]),
        &[],
        Default::default(),
        None,
    )
}
fn subject(_: &[u8; 32]) -> String {
    "writer".into()
}
fn user(id: u8) -> Atom {
    Atom::User(MlDsa65Did::from_digest([id; 32]).to_string())
}
/// The people who may read the classes 1 and 2.
fn private() -> Vec<Atom> {
    [1, 3, 4, 5].map(user).into()
}
fn asking(id: u8) -> Asking {
    let person = PrincipalId([id; 32]);
    Asking {
        person,
        payer: commonfabric_core_exec::roles::Payer::Person(person),
    }
}
fn integrity() -> IntegrityAtom {
    IntegrityAtom::PolicyCertified {
        policy_id: "encoder".into(),
        enforcer: None,
    }
}

fn open(store: Store) -> Outbox {
    Outbox::open(EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap())
        .unwrap()
}

struct Fixture {
    rule: DerivedRequests,
    site: Site,
    binding: Binding,
    outbox: Outbox,
    sinks: BTreeMap<[u8; 32], SinkSpec>,
    hash: [u8; 32],
    ingress: u64,
    dir: Temp,
}

impl Fixture {
    fn new() -> Self {
        let f = Self::install(decode_hashed_executable(plan()).unwrap().0);
        assert_eq!(f.site.freshness_interval_ms.unwrap().get(), 60_000);
        f
    }

    fn install(p: ExecutablePlan) -> Self {
        let hash = executable_hash(&p).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
        let site = Site::from_plan(
            &verified,
            INSTANCE,
            *p.rules.keys().next().unwrap(),
            "encoder",
        )
        .unwrap();
        let dir = Temp::new();
        let mut store = Store::open(dir.0.join("space")).unwrap();
        store.install_plan(&p).unwrap();
        store
            .set_member(Subject::Principal(WRITER), Some(Role::Owner))
            .unwrap();
        for id in 2..=5 {
            let reader = Subject::Principal(PrincipalId([id; 32]));
            store.set_member(reader, Some(Role::Reader)).unwrap();
        }
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |tx| {
                let restricted = Label {
                    confidentiality: vec![private()],
                    ..Default::default()
                };
                assert_eq!(tx.intern_class(restricted.clone())?, 1);
                assert_eq!(
                    tx.intern_class(Label {
                        integrity: vec![IntegrityAtom::AuthoredBy {
                            sender: "writer".into(),
                            message_id: None
                        }],
                        ..restricted
                    })?,
                    2
                );
                Ok(())
            })
            .unwrap();
        let sinks = BTreeMap::from([(
            SINK,
            SinkSpec {
                sink_id: SINK,
                integrity: vec![integrity()],
                repeatable: true,
                idempotent: true,
                max_retries: 0,
                max_requests: 64,
                max_response_bytes: 1024,
                recipient: Recipient::Service,
            },
        )]);
        let binding = Binding {
            sink_id: SINK,
            parameters: embedding_parameters([7; 32], 256),
            allow_demand: true,
            expires_at_ms: 1_000_000,
            debounce_ms: 0,
            max_requests: 64,
            charge_per_request: 1,
            charge_limit: 64,
            interval_ms: 1000.try_into().unwrap(),
        };
        let rule = DerivedRequests::new(site.clone(), binding.clone());
        Self {
            rule,
            site,
            binding,
            outbox: open(store),
            sinks,
            hash: hash.0,
            ingress: 10000,
            dir,
        }
    }

    fn reset(&mut self) {
        self.rule = DerivedRequests::new(self.site.clone(), self.binding.clone());
    }

    fn ask(&mut self, id: u8, class: u32, payload: &[u8], now: u64) {
        self.rule
            .demand(demand(id), asking(id), class, payload.to_vec(), now);
    }

    fn event(&self, time: i64) -> QueuedEvent {
        QueuedEvent {
            ingress: self.ingress,
            principal: WRITER.0,
            target: self.site.target().encode(),
            retry_key: None,
            plan_hash: self.hash,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: time,
            random_seed: [0; 32],
            provenance: None,
        }
    }

    fn fire(&mut self, time: i64) -> BatchReport {
        self.ingress += 1;
        let event = self.event(time);
        self.rule
            .fire(&mut self.outbox, &OutboxCheck { sinks: &self.sinks }, event)
            .unwrap()
    }

    fn read(&self, id: u8, class: u32, now: u64) -> Option<DerivedState> {
        self.rule
            .read(&self.outbox, demand(id), class, &clearance(id, now), now)
            .unwrap()
    }

    fn rows(&self) -> Vec<Row> {
        self.outbox
            .store()
            .reader()
            .unwrap()
            .read(|s| s.scan_relation(self.site.relation))
            .unwrap()
    }

    fn reserve(&mut self, id: RequestId, time: i64) {
        let request = self.outbox.request(id).unwrap().unwrap();
        self.outbox.reserve(&request, time).unwrap();
    }

    fn settle(&mut self, id: RequestId, response: OutboxResponse, time: i64) {
        self.answer(id, response, time, true);
    }

    fn answer(&mut self, id: RequestId, response: OutboxResponse, time: i64, receive: bool) {
        if self.outbox.request(id).unwrap().unwrap().state == State::Pending {
            self.reserve(id, time)
        }
        let request = self.outbox.request(id).unwrap().unwrap();
        self.outbox
            .record(
                &request,
                Egress {
                    response: response.clone(),
                    recorded_at_ms: time,
                    retry: false,
                },
            )
            .unwrap();
        let request = self.outbox.request(id).unwrap().unwrap();
        self.outbox.settle(&request, response).unwrap();
        if receive {
            self.receive(id, time);
        }
    }

    fn receive(&mut self, id: RequestId, time: i64) {
        self.receive_as(id, time, None);
    }

    fn receive_as(&mut self, id: RequestId, time: i64, instead: Option<LostAnswer>) {
        let request = self.outbox.request(id).unwrap().unwrap();
        let mut event = self.event(time);
        event.ingress = self.outbox.response(id).unwrap().unwrap().ingress;
        event.principal = request.principal.0;
        event.target = EventTarget {
            instance: INSTANCE,
            handler: self.site.receiver,
            owning_row: request.binding.owning_row,
        }
        .encode();
        let report = self
            .site
            .receive(&mut self.outbox, event, &[], instead)
            .unwrap();
        assert_eq!(report.accepted, 1);
        if let Some(error) = instead {
            let mut answer = self.outbox.response(id).unwrap().unwrap();
            if matches!(answer.response, OutboxResponse::Ok(_)) {
                answer.response = error.response();
            }
            let head = report.durable;
            let batch = self
                .outbox
                .store()
                .read(|snapshot| {
                    commonfabric_core_store::log::read_batch(snapshot, head.generation, head.batch)
                })
                .unwrap()
                .unwrap();
            assert_eq!(batch.events[0].arguments, [answer.argument().unwrap()]);
        }
    }
}

#[test]
fn a_shorter_interval_of_an_installed_plan_counts_as_one_minute() {
    let (mut p, _) = decode_hashed_executable(plan()).unwrap();
    let interval = p.constants.iter_mut().find_map(|constant| match constant {
        Constant::Value {
            value: Literal::Int { value },
            ..
        } if *value == 60_000 => Some(value),
        _ => None,
    });
    *interval.unwrap() = 1000;
    let mut f = Fixture::install(p);
    assert_eq!(f.site.freshness_interval_ms.unwrap().get(), 1000);
    assert_eq!(f.site.freshness_period_ms(), Some(60_000));

    // The answer arrives three seconds after the request. The page shows it, and
    // the request is not issued again before the minute ends.
    f.ask(1, 1, b"query", 61_000);
    let id = f.fire(61_000).outbox[0].idempotency_key;
    f.settle(id, OutboxResponse::Ok(b"answer".to_vec()), 64_000);
    for time in [64_000, 119_999] {
        assert!(matches!(
            f.read(1, 1, time),
            Some(DerivedState::Ready { .. })
        ));
        assert!(f.fire(time as i64).outbox.is_empty());
    }
    assert_eq!(f.fire(120_000).outbox.len(), 1);
}

#[test]
fn standing_embedding_advances_only_the_sole_readers_partition() {
    use commonfabric_core_exec::effects::embed::{EmbeddingBinding, EmbeddingIndex, EmbeddingText};
    use commonfabric_core_ir::identity::Id;

    let mut f = Fixture::new();
    let alice = MlDsa65Did::from_digest([2; 32]);
    let audience = vec![vec![Atom::User(alice.to_string())]];
    let class = LabelStore::open(f.outbox.store())
        .unwrap()
        .write(f.outbox.store_mut(), |tx| {
            tx.intern_class(Label {
                confidentiality: audience,
                ..Default::default()
            })
        })
        .unwrap();
    let model = EmbeddingBinding {
        sink_id: SINK,
        model_id: [7; 32],
        dimension: 256,
    };
    let mut index = EmbeddingIndex::new(f.site.clone(), model, f.binding.clone()).unwrap();
    let text = EmbeddingText {
        position: 1,
        existence: class,
        class,
        text: "private".into(),
    };
    let positions = |f: &Fixture| f.outbox.store().read(|s| s.image_positions()).unwrap();
    let before = positions(&f);
    let mut event = f.event(1);
    event.principal = [2; 32];
    let report = index
        .write(
            [(Id::from_bytes([3; 32]), Some(text))],
            &mut f.outbox,
            &OutboxCheck { sinks: &f.sinks },
            event,
        )
        .unwrap();
    assert_eq!(report.outbox.len(), 1);
    let rows = f.rows();
    let [row] = rows.as_slice() else { panic!() };
    assert_eq!(row.partition, u32::from_le_bytes([2; 4]));
    assert_eq!(row.issuer, Some(alice.digest()));
    let owner = f
        .outbox
        .store()
        .read(|s| s.partition_principal(row.partition))
        .unwrap();
    assert_eq!(owner, Some(alice.digest()));
    assert_eq!(row.fields[&7], Value::Bytes(vec![2; 32]));
    let after = positions(&f);
    assert_eq!(after.space_position, before.space_position);
    assert!(after.partitions.get(&row.partition) > before.partitions.get(&row.partition));
}

#[test]
fn standing_embedding_counts_visitors_together_and_a_member_separately() {
    use commonfabric_core_exec::effects::embed::{EmbeddingBinding, EmbeddingIndex, EmbeddingText};
    use commonfabric_core_ir::identity::Id;

    let mut f = Fixture::new();
    f.outbox
        .store_mut()
        .set_member(Subject::Everyone, Some(Role::Writer))
        .unwrap();
    let model = EmbeddingBinding {
        sink_id: SINK,
        model_id: [7; 32],
        dimension: 256,
    };
    f.binding.charge_limit = f.binding.charge_per_request;
    let mut index = EmbeddingIndex::new(f.site.clone(), model, f.binding.clone()).unwrap();

    for (person, word, expected) in [(7, "first", 1), (8, "second", 0), (1, "member", 1)] {
        let mut event = f.event(1);
        f.ingress += 1;
        event.principal = [person; 32];
        let text = EmbeddingText {
            position: 1,
            existence: 0,
            class: 0,
            text: word.into(),
        };
        let report = index
            .write(
                [(Id::from_bytes([person; 32]), Some(text))],
                &mut f.outbox,
                &OutboxCheck { sinks: &f.sinks },
                event,
            )
            .unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(report.outbox.len(), expected, "{word}");
        if let [sent] = report.outbox.as_slice() {
            assert_eq!(sent.principal, [person; 32]);
        }
    }
    let rows = f.rows();
    assert_eq!(rows.len(), 2);
    for payer in [INSTANCE, WRITER.0] {
        assert!(
            rows.iter()
                .any(|row| row.fields[&7] == Value::Bytes(payer.to_vec()))
        );
    }
}

#[test]
fn pending_and_outbox_commit_together_and_deduplicate_across_reopen() {
    let mut f = Fixture::new();
    assert!(f.fire(0).outbox.is_empty());
    assert!(f.rows().is_empty());
    f.ask(1, 0, b"first", 1);
    let report = f.fire(1);
    assert_eq!((report.handler_row_writes, report.outbox.len()), (1, 1));
    let id = report.outbox[0].idempotency_key;
    assert_eq!(
        f.read(1, 0, 1),
        Some(DerivedState::Pending {
            request_id: id,
            started_at_ms: 1
        })
    );
    assert_eq!(
        f.outbox.request(id).unwrap().unwrap().batch,
        report.durable.batch
    );
    drop(f.outbox);
    f.outbox = open(Store::open(f.dir.0.join("space")).unwrap());
    f.reset();
    f.ask(1, 0, b"first", 2);
    assert!(f.fire(2).outbox.is_empty());
    assert_eq!(f.outbox.ready().unwrap(), [id]);
    f.settle(id, OutboxResponse::Ok(b"done".to_vec()), 3);
    assert!(f.fire(4).outbox.is_empty());
    assert!(
        matches!(f.read(1,0,4),Some(DerivedState::Ready{payload_bytes,..}) if payload_bytes==b"done")
    );
}

#[test]
fn a_lost_answer_leaves_an_error_and_a_new_request_can_follow() {
    for (instead, failure) in [
        (LostAnswer::Expired, DerivedFailure::Sink(Failure::Expired)),
        (LostAnswer::Unknown, DerivedFailure::Unknown),
    ] {
        let mut f = Fixture::new();
        f.ask(1, 0, b"first", 1);
        let id = f.fire(1).outbox[0].idempotency_key;
        f.answer(id, OutboxResponse::Ok(b"done".to_vec()), 2, false);
        f.receive_as(id, 3, Some(instead));
        assert_eq!(
            f.read(1, 0, 3),
            Some(DerivedState::Failed {
                failure,
                received_at_ms: 3
            })
        );
        // The service can still finish. A second answer makes no second event,
        // so it can run no handler again.
        let request = f.outbox.request(id).unwrap().unwrap();
        let late = OutboxResponse::Ok(b"late".to_vec());
        let egress = Egress {
            response: late.clone(),
            recorded_at_ms: 4,
            retry: false,
        };
        assert!(f.outbox.record(&request, egress).is_err());
        assert!(f.outbox.settle(&request, late).is_err());
        let events = f.outbox.store().read(pending_internal).unwrap();
        assert!(events.is_empty());
        assert!(matches!(f.read(1, 0, 4), Some(DerivedState::Failed { .. })));
        // The row keeps its error for this request, and another payload asks again.
        assert!(f.fire(4).outbox.is_empty());
        f.ask(1, 0, b"second", 2000);
        assert_eq!(f.fire(2000).outbox.len(), 1);
    }
}

#[test]
fn a_lost_failure_stays_the_failure_it_is() {
    for (response, failure, text) in [
        (
            OutboxResponse::Error(Failure::Connector),
            DerivedFailure::Sink(Failure::Connector),
            b"Connector".as_slice(),
        ),
        (OutboxResponse::Unknown, DerivedFailure::Unknown, b"Unknown"),
    ] {
        let mut f = Fixture::new();
        f.ask(1, 0, b"first", 1);
        let id = f.fire(1).outbox[0].idempotency_key;
        f.answer(id, response, 2, false);
        f.receive_as(id, 3, Some(LostAnswer::Expired));
        assert_eq!(
            f.read(1, 0, 3),
            Some(DerivedState::Failed {
                failure,
                received_at_ms: 3
            })
        );
        let rows = f.rows();
        let [row] = rows.as_slice() else {
            panic!("{rows:?}")
        };
        assert_eq!(row.fields[&10], Value::Bytes(text.to_vec()));
    }
}

#[test]
fn viewers_share_within_a_class_and_cannot_cross_classes() {
    let mut f = Fixture::new();
    f.ask(1, 0, b"same", 0);
    f.ask(2, 0, b"same", 0);
    let a = f.fire(0);
    assert_eq!(a.outbox.len(), 1);
    f.ask(3, 1, b"same", 1);
    let b = f.fire(1);
    assert_eq!(b.outbox.len(), 1);
    assert_eq!(f.rows().len(), 2);
    f.settle(a.outbox[0].idempotency_key, OutboxResponse::Ok(vec![11]), 2);
    f.settle(b.outbox[0].idempotency_key, OutboxResponse::Ok(vec![22]), 3);
    assert_eq!(f.read(1, 0, 3), f.read(2, 0, 3));
    for (id, class, value) in [(1, 0, 11), (3, 1, 22)] {
        assert!(
            matches!(f.read(id,class,3),Some(DerivedState::Ready{payload_bytes,..}) if payload_bytes==[value])
        );
        assert_eq!(f.read(id, 1 - class, 3), None);
        // Whoever may not read the request does not read its answer.
        let read = f
            .rule
            .read(&f.outbox, demand(id), class, &clearance(6, 0), 3);
        assert_eq!(read.unwrap().is_some(), class == 0);
    }
}

#[test]
fn bucket_boundary_rotates_a_live_consumer_only() {
    let mut f = Fixture::new();
    f.ask(1, 0, b"first", 0);
    let id = f.fire(0).outbox[0].idempotency_key;
    f.settle(id, OutboxResponse::Ok(vec![42]), 1);
    assert!(f.fire(59_999).outbox.is_empty());
    assert!(matches!(
        f.read(1, 0, 59_999),
        Some(DerivedState::Ready { .. })
    ));
    assert_eq!(f.read(1, 0, 60_000), None);
    assert_eq!(f.fire(60_000).outbox.len(), 1);
    assert_eq!(f.rows().len(), 2);
    assert!(matches!(
        f.read(1, 0, 60_000),
        Some(DerivedState::Pending { .. })
    ));
    f.rule.release(demand(1));
    assert!(f.fire(120_000).outbox.is_empty());
    assert!(f.outbox.ready().unwrap().is_empty());
}

#[test]
fn cancels_only_the_last_consumer_and_a_late_cancel_cannot_overwrite_a_reissue() {
    let mut f = Fixture::new();
    f.ask(1, 0, b"a", 0);
    f.ask(2, 0, b"a", 0);
    let id = f.fire(0).outbox[0].idempotency_key;
    f.ask(1, 0, b"b", 1);
    let b = f.fire(1).outbox[0].idempotency_key;
    assert_eq!(f.outbox.ready().unwrap().len(), 2);
    f.rule.release(demand(2));
    assert!(f.fire(2).outbox.is_empty());
    assert_eq!(f.outbox.ready().unwrap(), [b]);
    assert_eq!(f.rows().len(), 1);
    f.ask(1, 0, b"a", 3);
    let new = f.fire(3).outbox[0].idempotency_key;
    assert_ne!(id, new);
    f.receive(id, 4);
    assert_eq!(
        f.read(1, 0, 4),
        Some(DerivedState::Pending {
            request_id: new,
            started_at_ms: 3
        })
    );
    assert_eq!(f.outbox.ready().unwrap(), [new]);
}

#[test]
fn debounces_ten_changes_and_never_displays_a_superseded_result() {
    let mut f = Fixture::new();
    f.site.freshness_interval_ms = None;
    f.binding.debounce_ms = 150;
    f.reset();
    f.ask(1, 0, b"old", 0);
    let id = f.fire(150).outbox[0].idempotency_key;
    f.reserve(id, 151);
    for i in 0..10 {
        let time = 200 + i * 100;
        f.ask(1, 0, &[i as u8], time);
        assert!(f.fire(time as i64).outbox.is_empty());
    }
    f.settle(id, OutboxResponse::Ok(b"old".to_vec()), 1150);
    assert_eq!(f.read(1, 0, 1150), None);
    let current = f.fire(1250);
    assert_eq!(current.outbox.len(), 1);
    assert_eq!(current.outbox[0].payload, [9]);
    f.settle(
        current.outbox[0].idempotency_key,
        OutboxResponse::Ok(b"new".to_vec()),
        1251,
    );
    assert!(
        matches!(f.read(1,0,1251),Some(DerivedState::Ready{payload_bytes,..}) if payload_bytes==b"new")
    );
    f.ask(1, 0, b"old", 4000);
    assert!(f.fire(4000).outbox.is_empty());
    assert!(
        matches!(f.read(1,0,4000),Some(DerivedState::Ready{payload_bytes,..}) if payload_bytes==b"old")
    );
}

#[test]
fn a_class_without_its_deadline_does_not_stop_the_other_requests() {
    let mut f = Fixture::new();
    let queue = &mut f.outbox;
    let class = LabelStore::open(queue.store())
        .unwrap()
        .write(queue.store_mut(), |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::Expires(60)]],
                ..Default::default()
            })
        })
        .unwrap();
    assert!(
        LabelStore::open(queue.store())
            .unwrap()
            .label(class)
            .is_none()
    );
    f.ask(1, class, b"bound", 0);
    f.ask(2, 0, b"public", 0);
    let report = f.fire(0);
    assert_eq!(report.outbox.len(), 1);
    assert_eq!(report.outbox[0].payload, b"public");
    assert_eq!(f.rows().len(), 1);
}

#[test]
fn a_missing_policy_record_does_not_settle_a_request_as_denied() {
    let mut f = Fixture::new();

    let queue = &mut f.outbox;
    let class = LabelStore::open(queue.store())
        .unwrap()
        .write(queue.store_mut(), |tx| {
            let policy = commonfabric_core_kernel::PolicyRef {
                module: [1; 32],
                symbol: "readers".into(),
                digest: [2; 32],
                space: [3; 32],
            };
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::ModulePolicy(Box::new(policy))]],
                ..Default::default()
            })
        })
        .unwrap();
    f.ask(1, class, b"x", 0);
    f.ingress += 1;
    let event = f.event(0);
    assert!(
        f.rule
            .fire(&mut f.outbox, &OutboxCheck { sinks: &f.sinks }, event)
            .is_err()
    );
    assert!(f.rows().is_empty());
}

#[test]
fn refuses_disabled_and_non_repeatable_sinks_and_what_a_person_may_not_send() {
    for case in 0..4 {
        let mut f = Fixture::new();
        match case {
            0 => f.binding.allow_demand = false,
            1 => f.sinks.get_mut(&SINK).unwrap().repeatable = false,
            2 => f.sinks.get_mut(&SINK).unwrap().recipient = Recipient::Everyone,
            _ => {}
        }
        f.reset();
        f.rule.demand(
            demand(1),
            asking(if case == 3 { 2 } else { 1 }),
            1,
            b"value".to_vec(),
            0,
        );
        assert!(f.fire(0).outbox.is_empty());
        assert!(f.rows().is_empty());
        assert_eq!(
            f.read(1, 1, 0),
            Some(DerivedState::Failed {
                failure: DerivedFailure::Sink(Failure::Denied),
                received_at_ms: 0
            })
        );
    }
}

#[test]
fn a_waiting_page_request_stops_when_the_service_is_no_longer_repeatable() {
    let mut f = Fixture::new();
    f.ask(3, 0, b"x", 0);
    let id = f.fire(0).outbox[0].idempotency_key;
    let request = f.outbox.request(id).unwrap().unwrap();
    f.sinks.get_mut(&SINK).unwrap().repeatable = false;
    let check = OutboxCheck { sinks: &f.sinks };
    assert!(matches!(
        check.verify(f.outbox.store(), &request, 1),
        Err(Failure::Canceled)
    ));
}

#[test]
fn a_reader_asks_and_the_answer_of_a_sent_request_needs_nobody() {
    let mut f = Fixture::new();
    let reader = PrincipalId([3; 32]);
    // Without declared readers, only the member list says who may read it.
    f.ask(3, 0, b"x", 0);
    let id = f.fire(0).outbox[0].idempotency_key;
    let request = f.outbox.request(id).unwrap().unwrap();
    assert_eq!(request.principal, reader);
    let check = OutboxCheck { sinks: &f.sinks };
    check.verify(f.outbox.store(), &request, 0).unwrap();

    let member = Subject::Principal(reader);
    f.outbox.store_mut().set_member(member, None).unwrap();
    // An attempt that failed changes nothing about it.
    for attempt in [0, 1] {
        let request = Request {
            attempt,
            ..request.clone()
        };
        let refused = check.verify(f.outbox.store(), &request, 0);
        assert!(matches!(refused, Err(Failure::Canceled)));
    }
    f.settle(id, OutboxResponse::Ok(b"done".to_vec()), 1);
    assert!(matches!(f.read(3, 0, 1), Some(DerivedState::Ready { .. })));
}

/// Two people may read what a page asks, and share its request. The one who asked
/// first loses access after an attempt has failed, and the other one asks again.
#[test]
fn a_shared_request_goes_on_for_the_next_reader() {
    let mut f = Fixture::new();
    f.ask(3, 0, b"x", 0);
    let first = f.fire(0).outbox[0].idempotency_key;
    f.reserve(first, 1);
    let reader = Subject::Principal(PrincipalId([3; 32]));
    f.outbox.store_mut().set_member(reader, None).unwrap();
    let request = f.outbox.request(first).unwrap().unwrap();
    let check = OutboxCheck { sinks: &f.sinks };
    assert!(matches!(
        check.verify(f.outbox.store(), &request, 2),
        Err(Failure::Canceled)
    ));
    f.settle(first, OutboxResponse::Error(Failure::Canceled), 2);
    assert!(f.rows().is_empty());
    f.ask(1, 0, b"x", 1000);
    let second = f.fire(1000).outbox[0].idempotency_key;
    let request = f.outbox.request(second).unwrap().unwrap();
    assert_eq!(request.principal, PrincipalId([1; 32]));
}

#[test]
fn one_batch_for_fifty_rows_with_separate_rate_limits_per_person() {
    let mut f = Fixture::new();
    f.binding.max_requests = 50;
    f.site.freshness_interval_ms = None;
    f.reset();
    for id in 1..=50 {
        f.rule.demand(
            Demand {
                row: [id; 32],
                ..demand(1)
            },
            asking(1),
            0,
            vec![id],
            0,
        );
    }
    let report = f.fire(0);
    assert_eq!(
        (
            report.accepted,
            report.handler_row_writes,
            report.outbox.len()
        ),
        (1, 50, 50)
    );
    // The limit holds for all labels of the person, and not for anybody else.
    f.ask(1, 1, b"blocked", 1);
    f.ask(3, 1, b"allowed", 1);
    assert_eq!(f.fire(1).outbox.len(), 1);
    assert!(matches!(
        f.read(1, 1, 1),
        Some(DerivedState::Failed {
            failure: DerivedFailure::Budget,
            ..
        })
    ));
    assert_eq!(f.fire(1000).outbox.len(), 1);
    assert_eq!(f.rows().len(), 52);
}

#[test]
fn settled_rows_keep_the_readers_and_replace_author_integrity_even_on_error() {
    let mut f = Fixture::new();
    f.ask(4, 2, b"private", 0);
    f.ask(5, 2, b"error", 0);
    for entry in f.fire(0).outbox {
        let response = if entry.payload == b"private" {
            OutboxResponse::Ok(vec![9])
        } else {
            OutboxResponse::Error(Failure::Timeout)
        };
        f.settle(entry.idempotency_key, response, 1);
    }
    assert!(matches!(
        f.read(5, 2, 1),
        Some(DerivedState::Failed {
            failure: DerivedFailure::Sink(Failure::Timeout),
            ..
        })
    ));
    let Some(DerivedState::Ready { response_label, .. }) = f.read(4, 2, 1) else {
        panic!()
    };
    assert_eq!(response_label.integrity(), [integrity()]);
    let mut readers = private();
    readers.sort();
    assert_eq!(response_label.confidentiality(), [readers]);
    let labels = LabelStore::open(f.outbox.store()).unwrap();
    let floor = Clearance::new(
        &make_principal(1, &[]),
        &[IntegrityPattern::AuthoredBy {
            sender: Some(subject(&WRITER.0)),
            message_id: None,
        }],
        labels.position(),
        None,
    );
    let can_write = |class| {
        labels
            .dictionary()
            .satisfies_integrity_id(&floor, labels.label(class).unwrap())
            .unwrap()
    };
    assert!(can_write(2));
    for row in f.rows() {
        assert!(!can_write(row.labels.integrity));
        assert_eq!(row.labels.derived, row.labels.integrity);
        assert!(matches!(&row.fields[&7],Value::Bytes(payer) if payer==&[4;32] || payer==&[5;32]));
    }
    assert!(f.fire(2).outbox.is_empty());
}

#[test]
fn digest_separates_binding_and_payload_boundaries() {
    let digest = request_digest(SINK, b"model/1", b"23");
    assert_ne!(digest, request_digest(SINK, b"model/12", b"3"));
    assert_ne!(digest, request_digest([1; 32], b"model/1", b"23"));
}

#[test]
fn evaluated_embedding_projects_the_bound_request_and_its_digest() {
    use commonfabric_core_exec::{
        Datum, Value as RuntimeValue, World, cfc::Session, eval::Evaluator, runtime::Read,
    };
    use commonfabric_core_ir::plan::{PlanTable, Text};
    use commonfabric_core_kernel::LabelDictionary;
    let mut f = Fixture::new();
    let (p, _) = decode_hashed_executable(plan()).unwrap();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let classes = LabelStore::open(f.outbox.store()).unwrap();
    let mut labels = LabelDictionary::new();
    labels.advance_positions(classes.position()).unwrap();
    let world = World::default();
    let identity = f.outbox.store().space_identity().unwrap();
    let session = Session::authenticated(
        Text::from("viewer"),
        labels.public(),
        Clearance::new(
            &make_principal(0, &private()),
            &[],
            classes.position(),
            None,
        ),
        vec![],
        vec![],
        0,
    );
    let inputs = PlanTable::new();
    let authority = PlanTable::new();
    let eval = Evaluator::new(&verified, &world, &session, &identity, &inputs, &authority);
    let private_label = labels
        .intern(Label {
            confidentiality: vec![private()],
            ..Default::default()
        })
        .unwrap();
    let input = Read::Embedding {
        sink: "encoder".into(),
        model: [7; 32],
        dimension: 256,
        text: Datum::new(RuntimeValue::Text(Text::from("hello")), private_label),
    };
    f.rule
        .demand_from_read(demand(1), asking(1), input, &eval, &mut labels, &classes)
        .unwrap();
    let report = f.fire(0);
    assert_eq!(report.outbox[0].payload, b"hello");
    assert_eq!(report.outbox[0].label, 1);
    assert_eq!(
        f.rows()[0].fields[&2],
        Value::Bytes(request_digest(SINK, &embedding_parameters([7; 32], 256), b"hello").to_vec())
    );
}

#[test]
fn people_who_count_as_one_share_the_charge_limit() {
    let mut f = Fixture::new();
    f.binding.charge_per_request = 5;
    f.binding.charge_limit = 9;
    f.reset();
    let visitor = |id| Asking {
        payer: commonfabric_core_exec::roles::Payer::Visitors([42; 32]),
        ..asking(id)
    };
    f.rule.demand(demand(1), visitor(1), 0, b"one".to_vec(), 0);
    f.fire(0);
    f.rule.demand(demand(2), visitor(2), 0, b"two".to_vec(), 1);
    assert!(f.fire(1).outbox.is_empty());
    assert_eq!(
        f.read(2, 0, 1),
        Some(DerivedState::Failed {
            failure: DerivedFailure::Budget,
            received_at_ms: 1
        })
    );
    assert_eq!(f.rows()[0].fields[&7], Value::Bytes(vec![42; 32]));
    // A listed person with the same identifier as the space pays separately.
    f.rule.demand(
        demand(1),
        Asking {
            payer: commonfabric_core_exec::roles::Payer::Person(PrincipalId([42; 32])),
            ..asking(1)
        },
        0,
        b"three".to_vec(),
        2,
    );
    assert_eq!(f.fire(2).outbox.len(), 1);
}

#[test]
fn retention_allows_a_new_request_for_an_unchanged_digest() {
    let mut f = Fixture::new();
    f.ask(1, 0, b"same", 0);
    let first = f.fire(0).outbox[0].idempotency_key;
    f.settle(first, OutboxResponse::Ok(vec![1]), 1);
    let id = f.rows()[0].id;
    f.outbox
        .store_mut()
        .write(|w| w.delete(f.site.relation, &id))
        .unwrap();
    let second = f.fire(2).outbox[0].idempotency_key;
    assert_ne!(first, second);
}
