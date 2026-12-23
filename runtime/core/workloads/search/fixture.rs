//! Runs an installed embedding site against the space writer and dispatcher.

use std::{collections::BTreeMap, fs, process::Command, sync::OnceLock};

use commonfabric_core_exec::{
    effects::embed::{EmbeddingBinding, EmbeddingIndex, EmbeddingState, EmbeddingText},
    outbox::{
        OutboxCheck, RequestId, SinkId, SinkSpec,
        derived::{Binding, DerivedRequestKey, PayerConfig, Site},
    },
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, Text, decode_executable},
};
use commonfabric_core_kernel::{Atom, Label, make_principal};
use commonfabric_core_server::{auth::did, connectors::OutboxDispatcher};
use commonfabric_core_store::{
    binding::Store,
    events::{AdmissionConfig, EventAdmission, PrincipalId},
    labels::{Grant, LabelStore},
    members::{Role, Subject},
    outbox::Outbox,
    sequencer::{BatchReport, QueuedEvent},
};
use commonfabric_core_verify::verify_plan;
use tempfile::TempDir;

use super::connector::EmbeddingTestConnector;

pub const ROWS: u32 = 32;
pub const FIRST: EmbeddingBinding = EmbeddingBinding {
    sink_id: [6; 32],
    model_id: [1; 32],
    dimension: 768,
};
const OWNER: PrincipalId = PrincipalId([4; 32]);
const GRANT: [u8; 32] = [7; 32];

pub fn secret() -> Atom {
    Atom::Service("private".into())
}

pub fn id(n: u32) -> Id {
    Id::from_bytes(commonfabric_core_ir::bundle::content_hash(&n.to_be_bytes()))
}

pub fn row(n: u32, text: &str, class: u32) -> (Id, Option<EmbeddingText>) {
    (
        id(n),
        Some(EmbeddingText {
            position: n.into(),
            existence: 0,
            class,
            text: Text::from(text),
        }),
    )
}

fn plan() -> ExecutablePlan {
    static PLAN: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = PLAN.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("main.ts");
        fs::write(
            &source,
            r#"import {embed, pattern, type PerSpace} from "@commonfabric/pattern-language";
            interface Input { text: PerSpace<string> }
            export const Search = pattern<Input, { waiting: boolean }>(s => {
                const answer = embed({sink: "encoder", text: s.text});
                return {waiting: answer.pending};
            });"#,
        )
        .unwrap();
        let output = Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--locked",
                "--quiet",
                "-p",
                "commonfabric-core-compiler",
                "--",
                "--compile",
            ])
            .arg(source)
            .arg("--out-dir")
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::read(dir.path().join("root.plan")).unwrap()
    });
    let mut plan = decode_executable(bytes).unwrap();
    // Give this workload exactly one full batch per interval before verification.
    plan.rules.values_mut().next().unwrap().budget.effects = ROWS;
    plan
}

fn open(store: Store) -> Outbox {
    Outbox::open(EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap())
        .unwrap()
}

pub struct Space {
    index: EmbeddingIndex,
    site: Site,
    hash: [u8; 32],
    sinks: BTreeMap<SinkId, SinkSpec>,
    pub connector: EmbeddingTestConnector,
    pub secret_class: u32,
    _dir: TempDir,
}

impl Space {
    pub fn new() -> (Self, Outbox) {
        let plan = plan();
        let verified = verify_plan(&plan).unwrap();
        let site = Site::from_plan(
            &verified,
            [5; 32],
            *plan.rules.keys().next().unwrap(),
            "encoder",
        )
        .unwrap();
        assert_eq!(site.freshness_interval_ms, None);
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        store.install_plan(&plan).unwrap();
        store
            .set_member(Subject::Principal(OWNER), Some(Role::Owner))
            .unwrap();
        let secret_class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                tx.record_grant(Grant {
                    id: GRANT,
                    kind: "send".into(),
                    resource: FIRST.sink_id,
                    grantee: Atom::User(did(&OWNER.0)),
                    deadline: None,
                })?;
                tx.intern_class(Label {
                    confidentiality: vec![vec![secret()]],
                    ..Default::default()
                })
            })
            .unwrap();
        let sink = SinkSpec {
            sink_id: FIRST.sink_id,
            ceiling: vec![],
            integrity: vec![],
            response_confidentiality: vec![],
            repeatable: true,
            idempotent: true,
            max_retries: 0,
            max_response_bytes: FIRST.dimension * 4,
        };
        let policy = Binding {
            sink_id: FIRST.sink_id,
            parameters: FIRST.parameters(),
            allow_demand: true,
            payer: Some(PayerConfig::SpaceBudget([9; 32])),
            grant: GRANT,
            expires_at_ms: 100_000,
            debounce_ms: 0,
            max_requests: ROWS,
            charge_per_request: 1,
            charge_limit: ROWS.into(),
            interval_ms: 1000.try_into().unwrap(),
        };
        let index = EmbeddingIndex::new(site.clone(), FIRST, policy).unwrap();
        (
            Self {
                index,
                site,
                hash: verified.hash().0,
                sinks: [(sink.sink_id, sink)].into(),
                connector: EmbeddingTestConnector::new(FIRST),
                secret_class,
                _dir: dir,
            },
            open(store),
        )
    }

    fn event(&self, now: i64) -> QueuedEvent {
        QueuedEvent {
            ingress: 1_000_000 + now as u64,
            principal: OWNER.0,
            target: self.site.target().encode(),
            plan_hash: self.hash,
            retry_key: None,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: now,
            random_seed: [0; 32],
        }
    }

    pub fn write(
        &mut self,
        outbox: &mut Outbox,
        now: i64,
        rows: impl IntoIterator<Item = (Id, Option<EmbeddingText>)>,
    ) -> BatchReport {
        let check = OutboxCheck {
            sinks: &self.sinks,
            subject: did,
        };
        self.index
            .write(rows, outbox, &check, self.event(now))
            .unwrap()
    }

    pub fn rebind(
        &mut self,
        outbox: &mut Outbox,
        now: i64,
        binding: EmbeddingBinding,
    ) -> BatchReport {
        let check = OutboxCheck {
            sinks: &self.sinks,
            subject: did,
        };
        let report = self
            .index
            .rebind(binding, outbox, &check, self.event(now))
            .unwrap();
        self.connector.binding = binding;
        report
    }

    pub fn read(&self, outbox: &Outbox, n: u32, now: u64) -> EmbeddingState {
        self.index
            .read(id(n), outbox, &make_principal(now / 1000, &[secret()]), now)
            .unwrap()
            .unwrap()
    }

    pub fn entries(
        &self,
        outbox: &Outbox,
        rows: impl IntoIterator<Item = u32>,
        now: u64,
    ) -> Vec<commonfabric_core_store::vectors::Entry> {
        let classes = LabelStore::open(outbox.store()).unwrap();
        let facts = [secret()];
        let principal = make_principal(now / 1000, &facts);
        rows.into_iter()
            .map(|n| {
                self.index
                    .entry(0, id(n), outbox, &classes, &principal, now)
                    .unwrap()
                    .unwrap()
            })
            .collect()
    }

    pub fn dispatch(&mut self, outbox: Outbox, now: i64) -> Outbox {
        let mut dispatcher =
            OutboxDispatcher::open(outbox.into_store(), self.sinks.clone()).unwrap();
        let start = self.connector.received.len();
        dispatcher.dispatch(&mut self.connector, now).unwrap();
        let outbox = dispatcher.outbox();
        let identity = outbox.store().space_identity().unwrap();
        for record in &self.connector.received[start..] {
            let request = outbox.request(record.idempotency_key).unwrap().unwrap();
            assert_eq!(request.payload_bytes, record.payload);
            assert_eq!(record.binding.sink_id, request.sink_id);
            let key = DerivedRequestKey {
                instance: self.site.instance,
                call_site: self.site.call_site,
                digest: record.digest,
                label_class: request.request_label,
                freshness_bucket: 0,
            };
            assert_eq!(Some(key.row_id(&identity)), request.binding.owning_row);
        }
        assert!(outbox.ready().unwrap().is_empty());
        open(dispatcher.into_store())
    }

    pub fn receive(&self, outbox: &mut Outbox, id: RequestId, now: i64) {
        let response = outbox.response(id).unwrap().unwrap();
        let request = outbox.request(id).unwrap().unwrap();
        let mut event = self.event(now);
        event.ingress = response.ingress;
        event.target = commonfabric_core_store::events::EventTarget {
            instance: request.binding.instance,
            handler: request.binding.handler,
            owning_row: request.binding.owning_row,
        }
        .encode();
        assert_eq!(self.index.receive(outbox, event).unwrap().accepted, 1);
    }

    pub fn settle(&mut self, outbox: Outbox, now: i64) -> Outbox {
        let start = self.connector.received.len();
        let mut outbox = self.dispatch(outbox, now);
        for record in &self.connector.received[start..] {
            self.receive(&mut outbox, record.idempotency_key, now);
        }
        outbox
    }
}
