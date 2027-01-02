#![cfg(not(target_arch = "wasm32"))]

use std::{collections::BTreeMap, fs, path::PathBuf};

use commonfabric_core_exec::outbox::{
    OutboxCheck, OutboxResponse, SinkSpec, State,
    dialog::{
        Action, Budget, CallKind, Command, Destination, Dialog, Gesture, Message, Operation,
        ReadContext, RoleKind, Status, Tool, ToolResult, View,
    },
    recover,
};
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{identity::SiteId, plan::*};
use commonfabric_core_kernel::{
    Atom, Confidentiality, IntegrityAtom, IntegrityPattern, Label, Recipient, can_access,
    ref_writes::{ReferenceWrite, Requirement, Writer},
};
use commonfabric_core_store::{
    binding::{Result, Row, Store},
    events::{AdmissionConfig, EventAdmission, EventTarget, PrincipalId},
    labels::LabelStore,
    members::{Role, Subject},
    outbox::{Egress, Outbox},
    schema::{Index, RelationKey, Value},
    sequencer::{BatchReport, QueuedEvent},
};
use serde_json::json;

type Id = [u8; 32];
const INSTANCE: Id = [1; 32];
const PLAN: Id = [2; 32];
const TARGET: Id = [3; 32];
const USER: PrincipalId = PrincipalId([4; 32]);
const MESSAGES: RelationKey = RelationKey {
    lineage: LineageId([5; 32]),
    relation: RelationId(1),
};
const DATA: RelationKey = RelationKey {
    relation: RelationId(2),
    ..MESSAGES
};
const WRITER: Writer = Writer {
    artifact: PLAN,
    symbol: 10,
};

fn plan() -> ExecutablePlan {
    let fields: BTreeMap<_, _> = (0..12)
        .map(|i| {
            let bytes = matches!(i, 3 | 5 | 6 | 7 | 8 | 11);
            (
                FieldId(i),
                FieldDef {
                    ty: FieldType {
                        ty: TypeId(bytes.into()),
                        optional: true,
                        requires_integrity: None,
                    },
                    nested_path: None,
                    storage: StorageClass::Packed,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )
        })
        .collect();
    let types = vec![
        TypeDef::Int,
        TypeDef::Bytes,
        TypeDef::Row {
            fields: fields.iter().map(|(&i, f)| (i, f.ty.clone())).collect(),
        },
    ];
    let relation = RelationDef {
        row_type: TypeId(2),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields,
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: BTreeMap::new(),
        source: RelationSource::Stored,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: MESSAGES.lineage,
        },
        types,
        relations: BTreeMap::from([
            (MESSAGES.relation, relation.clone()),
            (DATA.relation, relation),
        ]),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

fn destination(n: u8) -> Destination {
    Destination {
        sink: [n; 32],
        site: SiteId([n + 2; 32]),
        receiver: n.into(),
        expires_at_ms: 10000,
    }
}

fn model() -> Label {
    Label {
        integrity: vec![IntegrityAtom::PolicyCertified {
            policy_id: "model".into(),
            enforcer: None,
        }],
        ..Default::default()
    }
}

fn secret() -> Atom {
    Atom::Service("private".into())
}

/// Only the person of the dialog may read a value with this label.
fn own() -> Atom {
    Atom::User(MlDsa65Did::from_digest(USER.0).to_string())
}

fn view(ctx: ReadContext<'_>, _: Option<Id>, _: &str) -> Result<(String, u32)> {
    assert_eq!(ctx.principal, USER);
    let row = ctx.store.reader()?.read(|s| s.get(DATA, &TARGET))?.unwrap();
    let Some(Value::Bytes(bytes)) = row.fields.get(&11) else {
        panic!()
    };
    Ok((
        String::from_utf8(bytes.clone()).unwrap(),
        row.field_labels[&11],
    ))
}

fn expiring() -> Label {
    Label {
        confidentiality: vec![vec![Atom::Expires(5)]],
        ..Default::default()
    }
}

fn expiry_view(ctx: ReadContext<'_>, _: Option<Id>, _: &str) -> Result<(String, u32)> {
    let live = can_access(&ctx.viewer, &expiring());
    Ok((if live { "live" } else { "expired" }.into(), 0))
}

struct Fixture {
    outbox: Option<Outbox>,
    path: PathBuf,
    sinks: BTreeMap<Id, SinkSpec>,
    ingress: u64,
    budget: Budget,
    ceiling: Confidentiality,
    now_ms: i64,
    gesture: Gesture,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.outbox.take();
        fs::remove_dir_all(&self.path).unwrap();
    }
}

fn open(store: Store) -> Outbox {
    Outbox::open(EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap())
        .unwrap()
}

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "dialog-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        let mut store = Store::open(path.join("space")).unwrap();
        store.install_plan(&plan()).unwrap();
        store
            .set_member(Subject::Principal(USER), Some(Role::Owner))
            .unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        let mut sinks = BTreeMap::new();
        labels
            .write(&mut store, |tx| {
                assert_eq!(
                    tx.intern_class(Label {
                        confidentiality: vec![vec![secret()]],
                        ..Default::default()
                    })?,
                    1
                );
                assert_eq!(
                    tx.intern_class(Label {
                        integrity: vec![IntegrityAtom::AuthoredBy {
                            sender: "alice".into(),
                            message_id: None
                        }],
                        ..Default::default()
                    })?,
                    2
                );
                for (sender, confidentiality, class) in
                    [("bea", vec![], 3), ("alice", vec![vec![secret()]], 4)]
                {
                    assert_eq!(
                        tx.intern_class(Label {
                            integrity: vec![IntegrityAtom::AuthoredBy {
                                sender: sender.into(),
                                message_id: None,
                            }],
                            confidentiality,
                        })?,
                        class
                    );
                }
                assert_eq!(
                    tx.intern_class(Label {
                        confidentiality: vec![vec![own()]],
                        ..Default::default()
                    })?,
                    5
                );
                for dest in [destination(20), destination(30)] {
                    sinks.insert(
                        dest.sink,
                        SinkSpec {
                            sink_id: dest.sink,
                            integrity: model().integrity,
                            repeatable: false,
                            idempotent: false,
                            max_retries: 0,
                            max_requests: 64,
                            max_response_bytes: 8192,
                            recipient: Recipient::Service,
                        },
                    );
                }
                Ok(())
            })
            .unwrap();
        store
            .write(|w| {
                w.upsert(
                    DATA,
                    &Row {
                        id: TARGET,
                        owner: INSTANCE,
                        partition: 0,
                        issuer: None,
                        expiry: None,
                        version: 0,
                        occurrence: None,
                        labels: Default::default(),
                        fields: BTreeMap::from([(11, Value::Bytes(b"secret".to_vec()))]),
                        field_labels: BTreeMap::from([(11, 1)]),
                        reference_labels: Default::default(),
                        visibility: BTreeMap::from([(Index::Owner, 0)]),
                    },
                )
            })
            .unwrap();
        Self {
            outbox: Some(open(store)),
            path,
            sinks,
            ingress: 100000,
            budget: Budget {
                turns: 3,
                steps_per_turn: 4,
                hops: 5,
                charge_per_request: 2,
                charge_limit: 20,
            },
            ceiling: vec![vec![secret()]],
            now_ms: 1,
            gesture: |event, proposal| {
                (event.evidence.as_deref() == Some(&proposal.id)).then_some(2)
            },
        }
    }

    fn restart(&mut self) {
        self.outbox.take();
        self.outbox = Some(open(Store::open(self.path.join("space")).unwrap()));
    }

    fn queue(&self) -> &Outbox {
        self.outbox.as_ref().unwrap()
    }

    fn rows(&self) -> Vec<Message> {
        self.dialog().messages(self.queue().store()).unwrap()
    }

    fn data(&self) -> Row {
        self.queue()
            .store()
            .reader()
            .unwrap()
            .read(|s| s.get(DATA, &TARGET))
            .unwrap()
            .unwrap()
    }

    fn dialog(&self) -> Dialog<'static> {
        Dialog {
            instance: INSTANCE,
            plan: PLAN,
            relation: MESSAGES,
            principal: USER,
            facts: &[],
            ceiling: self.ceiling.clone(),
            system: "Help".into(),
            model: destination(20),
            budget: self.budget,
            tools: BTreeMap::new(),
            add: 1,
            rule: 2,
            stop: 3,
            approve: 4,
            subject: |_| "alice".into(),
            verify_gesture: self.gesture,
        }
    }

    fn run(&mut self, action: Action) -> Option<BatchReport> {
        self.try_run(action, None).unwrap()
    }

    fn try_run(
        &mut self,
        action: Action,
        evidence: Option<Vec<u8>>,
    ) -> Result<Option<BatchReport>> {
        let mut d = self.dialog();
        let trusted = model();
        let facts = [Atom::User("alice".into()), secret()];
        d.facts = &facts;
        let floor = [IntegrityPattern::PolicyCertified {
            policy_id: Some("model".into()),
            enforcer: None,
        }];
        let rule = Requirement {
            writers: &[WRITER],
            floor: &[],
            visibility: &trusted,
        };
        for (name, field, require_author, confirmation) in [
            ("edit", 3, false, false),
            ("author", 5, true, false),
            ("confirm", 5, true, true),
        ] {
            let policy = ReferenceWrite {
                writer: WRITER,
                actor: &trusted,
                plan: &trusted,
                supplier: &trusted,
                field: Requirement {
                    floor: if require_author { &[] } else { &floor },
                    ..rule
                },
                reference: rule,
                input_floor: if require_author { &[] } else { &floor },
                input_visibility: &trusted,
                supplier_env: Default::default(),
                env: Default::default(),
            };
            d.tools.insert(
                name.into(),
                Tool {
                    handler: 10,
                    confirmation,
                    operation: Operation::Write {
                        relation: DATA,
                        field,
                        policy: Box::new(policy),
                        ceiling: &trusted,
                        require_author,
                    },
                },
            );
        }
        for (name, handler, view) in [("read", 11, view as View), ("expiry", 13, expiry_view)] {
            d.tools.insert(
                name.into(),
                Tool {
                    handler,
                    confirmation: false,
                    operation: Operation::View(view),
                },
            );
        }
        for (name, confirmation) in [("export", false), ("accept", true)] {
            d.tools.insert(
                name.into(),
                Tool {
                    handler: 14,
                    confirmation,
                    operation: Operation::Export {
                        view: None,
                        input: json!({"properties":{"input":{"type":"string"}}}),
                        result: json!({"type":"string"}),
                    },
                },
            );
        }
        d.tools.insert(
            "send".into(),
            Tool {
                handler: 12,
                confirmation: false,
                operation: Operation::Effect(destination(30)),
            },
        );
        self.ingress += 1;
        let (handler, owning_row, ingress) = match action {
            Action::AddMessage(..) => (d.add, None, self.ingress),
            Action::Fire(..) => (d.rule, None, self.ingress),
            Action::Stop => (d.stop, None, self.ingress),
            Action::ApproveProposal(id) => (d.approve, Some(id), self.ingress),
            Action::Dispatch(id) => {
                let rows = self.rows();
                let call = rows
                    .iter()
                    .find(|r| r.id == id)
                    .unwrap()
                    .call
                    .as_ref()
                    .unwrap();
                (d.tools[&call.name].handler, Some(id), self.ingress)
            }
            Action::Receive => {
                let row = self
                    .rows()
                    .into_iter()
                    .rev()
                    .find(|m| m.request.is_some())
                    .unwrap();
                let response = self.queue().response(row.request.unwrap())?.unwrap();
                (20, Some(row.id), response.ingress)
            }
        };
        let event = QueuedEvent {
            ingress,
            principal: USER.0,
            target: EventTarget {
                instance: INSTANCE,
                handler,
                owning_row,
            }
            .encode(),
            retry_key: None,
            plan_hash: PLAN,
            arguments: vec![],
            evidence,
            admitted_at_ms: self.now_ms,
            random_seed: [0; 32],
            provenance: None,
        };
        d.run_compiled(
            self.outbox.as_mut().unwrap(),
            &OutboxCheck { sinks: &self.sinks },
            event,
            Command::Action(action),
            &mut |_, event, tool, _, label, approval| {
                if tool.confirmation {
                    let approval = approval.expect("verified press");
                    assert_eq!(event.evidence.as_deref(), Some(approval.call.as_slice()));
                    assert_eq!(approval.proof, 4);
                    assert_eq!(label.integrity, model().integrity);
                    assert_eq!(label.confidentiality, vec![vec![secret()]]);
                    return Ok(Some(ToolResult {
                        writes: vec![],
                        text: "accepted".into(),
                        label: label.clone(),
                    }));
                }
                assert!(approval.is_none());
                Ok(Some(ToolResult {
                    writes: vec![],
                    text: "exported".into(),
                    label: expiring(),
                }))
            },
        )
    }

    fn start(&mut self) -> String {
        self.run(Action::AddMessage("hello".into(), 0)).unwrap();
        self.fire()
    }

    fn fire(&mut self) -> String {
        let report = self.run(Action::Fire(vec![TARGET], 0)).unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&report.outbox[0].payload).unwrap();
        let context: serde_json::Value =
            serde_json::from_str(payload["system"].as_str().unwrap().lines().nth(1).unwrap())
                .unwrap();
        context["handles"][0].as_str().unwrap().into()
    }

    fn record(&mut self, reply: serde_json::Value) -> Id {
        let out = self.outbox.as_mut().unwrap();
        let id = out.ready().unwrap()[0];
        out.reserve(&out.request(id).unwrap().unwrap(), 1).unwrap();
        out.record(
            &out.request(id).unwrap().unwrap(),
            Egress {
                response: OutboxResponse::Ok(serde_json::to_vec(&reply).unwrap()),
                recorded_at_ms: 2,
                retry: false,
            },
        )
        .unwrap();
        id
    }

    fn reply(&mut self, reply: serde_json::Value) -> Id {
        let id = self.record(reply);
        recover(self.outbox.as_mut().unwrap(), id, &self.sinks).unwrap();
        self.run(Action::Receive).unwrap();
        self.rows().last().unwrap().id
    }
}

#[test]
fn pending_turn_and_egress_survive_restart_and_only_settle_once() {
    let mut f = Fixture::new();
    assert!(f.run(Action::Fire(vec![], 0)).is_none());
    f.start();
    f.restart();
    assert_eq!(f.rows()[1].status, Status::Pending);
    assert!(f.run(Action::Fire(vec![], 0)).is_none());
    let id = f.record(json!({"text":"answer"}));
    f.restart();
    recover(f.outbox.as_mut().unwrap(), id, &f.sinks).unwrap();
    f.restart();
    f.run(Action::Receive).unwrap();
    assert!(f.run(Action::Receive).is_none());
    assert!(f.run(Action::Fire(vec![], 0)).is_none());
    let rows = f.rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].text, "answer");
    assert_eq!(rows[1].status, Status::Settled);
    assert_eq!(
        f.queue().request(id).unwrap().unwrap().state,
        State::Completed
    );
}

#[test]
fn model_integrity_is_required_on_both_value_and_reference_and_cannot_supply_authorship() {
    let mut f = Fixture::new();
    let h = f.start();
    f.reply(json!({"text":"","calls":[{"name":"edit","input":"yes","handle":h},{"name":"author","input":"no","handle":h}]}));
    f.restart();
    let rows = f.rows();
    let (a, b) = (&rows[2], &rows[3]);
    assert_ne!(
        a.call.as_ref().unwrap().retry_key(),
        b.call.as_ref().unwrap().retry_key()
    );
    f.run(Action::Dispatch(a.id)).unwrap();
    assert!(f.run(Action::Dispatch(a.id)).is_none());
    assert!(f.run(Action::Fire(vec![], 0)).is_none());
    f.run(Action::Dispatch(b.id)).unwrap();
    assert_eq!(f.data().fields[&3], Value::Bytes(b"yes".to_vec()));
    assert!(!f.data().fields.contains_key(&5));
    assert_eq!(f.rows().last().unwrap().status, Status::Error);
    assert!(f.run(Action::Fire(vec![], 0)).is_none());
}

#[test]
fn approving_a_proposal_cannot_supply_the_authorship_its_field_requires() {
    let mut f = Fixture::new();
    let h = f.start();
    let id = f.reply(json!({"text":"","calls":[{"name":"confirm","input":"yes","handle":h}]}));
    f.restart();
    assert_eq!(f.rows()[2].call.as_ref().unwrap().kind, CallKind::Proposal);
    assert!(f.run(Action::Dispatch(id)).is_none());
    assert!(
        f.try_run(Action::ApproveProposal(id), Some(vec![1]))
            .is_err()
    );
    assert!(!f.data().fields.contains_key(&5));
    f.try_run(Action::ApproveProposal(id), Some(id.to_vec()))
        .unwrap()
        .unwrap();
    assert!(!f.data().fields.contains_key(&5));
    assert_eq!(f.rows().last().unwrap().status, Status::Error);
    assert!(
        f.try_run(Action::ApproveProposal(id), Some(id.to_vec()))
            .unwrap()
            .is_none()
    );
}

#[test]
fn only_the_dialog_principals_press_approves_the_call_and_its_limits_stay() {
    let mut f = Fixture::new();
    f.start();
    let id = f.reply(json!({"text":"","calls":[{"name":"accept","input":"yes"}]}));
    f.restart();
    assert!(f.run(Action::Dispatch(id)).is_none());
    // Bea pressed on the right call in Alice's dialog.
    f.gesture = |event, row| (event.evidence.as_deref() == Some(&row.id)).then_some(3);
    assert!(
        f.try_run(Action::ApproveProposal(id), Some(id.to_vec()))
            .is_err()
    );
    assert_eq!(f.rows().last().unwrap().status, Status::Pending);
    f.gesture = |event, row| (event.evidence.as_deref() == Some(&row.id)).then_some(4);
    f.try_run(Action::ApproveProposal(id), Some(id.to_vec()))
        .unwrap()
        .unwrap();
    let result = f.rows().pop().unwrap();
    assert_eq!(result.status, Status::Settled);
    assert_eq!(result.text, "accepted");
    let labels = LabelStore::open(f.queue().store()).unwrap();
    let label = labels.class_shape(result.label).unwrap();
    assert_eq!(label.integrity(), model().integrity);
    assert_eq!(label.confidentiality(), &[vec![secret()]]);
    assert!(
        f.try_run(Action::ApproveProposal(id), Some(id.to_vec()))
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_missing_policy_record_does_not_commit_a_model_refusal() {
    let mut f = Fixture::new();
    f.run(Action::AddMessage("hello".into(), 0)).unwrap();
    let queue = f.outbox.as_mut().unwrap();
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
    assert!(f.try_run(Action::Fire(vec![], class), None).is_err());
    assert_eq!(f.rows().len(), 1);
}

#[test]
fn read_checks_its_ceiling_and_the_next_request_checks_the_joined_label() {
    for allowed in [true, false] {
        let mut f = Fixture::new();
        if !allowed {
            f.ceiling.clear();
        }
        f.start();
        let id = f.reply(json!({"text":"","calls":[{"name":"read","input":""}]}));
        f.run(Action::Dispatch(id)).unwrap();
        let result = f.rows().pop().unwrap();
        assert_eq!(result.role, RoleKind::ToolResult);
        if allowed {
            assert_eq!(result.text, "secret");
            assert_eq!(result.label, 1);
            f.restart();
            assert!(f.run(Action::Fire(vec![], 0)).unwrap().outbox.is_empty());
            assert_eq!(f.rows().last().unwrap().text, "Model request refused");
        } else {
            assert_eq!(result.status, Status::Error);
            assert_ne!(result.text, "secret");
        }
        assert!(f.queue().ready().unwrap().is_empty());
    }
}

#[test]
fn views_receive_a_viewer_whose_clock_uses_the_unit_of_expiry_atoms() {
    for (now_ms, text) in [(4_999, "live"), (5_999, "live"), (6_000, "expired")] {
        let mut f = Fixture::new();
        f.now_ms = now_ms;
        f.start();
        let id = f.reply(json!({"text":"","calls":[{"name":"expiry","input":""}]}));
        f.run(Action::Dispatch(id)).unwrap();
        assert_eq!(f.rows().pop().unwrap().text, text, "at {now_ms} ms");
    }
}

#[test]
fn an_export_with_an_unexpired_deadline_is_refused_and_leaves_a_readable_label() {
    let mut f = Fixture::new();
    f.ceiling = expiring().confidentiality;
    f.now_ms = 4_999;
    f.start();
    let id = f.reply(json!({"text":"","calls":[{"name":"export","input":""}]}));
    f.run(Action::Dispatch(id)).unwrap();
    f.restart();
    let result = f.rows().pop().unwrap();
    assert_eq!(result.role, RoleKind::ToolResult);
    assert_eq!(result.status, Status::Error);
    assert_eq!(result.text, "Tool refused");
    let labels = LabelStore::open(f.queue().store()).unwrap();
    assert!(labels.label(result.label).is_some());
}

/// A service that passes on what a model wrote returns one text.
#[test]
fn a_dialog_reads_the_calls_in_the_text_that_a_model_wrote() {
    let call = json!({"name":"send","input":"task"});
    for (written, shown, calls) in [
        (json!({"text":"Sent","calls":[call]}), "Sent", 1),
        (json!({"text":"Sent"}), "Sent", 0),
        (json!({"note":"Sent"}), r#"{"note":"Sent"}"#, 0),
        // An object of another form is what the person asked for.
        (
            json!({"note":"b","text":"a"}),
            r#"{"note":"b","text":"a"}"#,
            0,
        ),
    ] {
        let mut f = Fixture::new();
        f.start();
        let id = f.reply(json!({"text":written.to_string()}));
        let shows = f.rows().iter().filter(|row| row.text == shown).count();
        assert_eq!(shows, 1, "{written}");
        let called = f.rows().iter().filter(|row| row.call.is_some()).count();
        assert_eq!(called, calls, "{written}");
        if calls > 0 {
            assert_eq!(f.run(Action::Dispatch(id)).unwrap().outbox.len(), calls);
        }
    }
}

#[test]
fn replay_cannot_repeat_external_effect_even_after_restart() {
    let mut f = Fixture::new();
    f.start();
    let id = f.reply(json!({"text":"","calls":[{"name":"send","input":"task"}]}));
    let report = f.run(Action::Dispatch(id)).unwrap();
    assert_eq!(report.outbox.len(), 1);
    f.restart();
    assert!(f.run(Action::Receive).is_none());
    assert!(f.run(Action::Dispatch(id)).is_none());
    let req = f
        .queue()
        .request(report.outbox[0].idempotency_key)
        .unwrap()
        .unwrap();
    assert!(!req.repeatable);
    assert_eq!(req.payload_bytes, b"task");
    let out = f.outbox.as_mut().unwrap();
    out.reserve(&req, 3).unwrap();
    f.restart();
    recover(f.outbox.as_mut().unwrap(), req.request_id, &f.sinks).unwrap();
    assert!(f.queue().ready().unwrap().is_empty());
    assert_eq!(
        f.queue().request(req.request_id).unwrap().unwrap().state,
        State::Fenced
    );
}

#[test]
fn old_handles_and_reference_shaped_inputs_are_refused() {
    for invalid in 0..3 {
        let mut f = Fixture::new();
        let first = f.start();
        let id = f.reply(json!({"text":"","calls":[{"name":"edit","input":"one","handle":first}]}));
        f.run(Action::Dispatch(id)).unwrap();
        let next = f.fire();
        assert_ne!(first, next);
        let call = match invalid {
            0 => json!({"name":"edit","input":"bad","handle":first}),
            1 => json!({"name":"edit","input":{"ref":TARGET},"handle":next}),
            _ => json!({"name":"edit","input":"bad","handle":"forged"}),
        };
        f.reply(json!({"text":"","calls":[call]}));
        assert_eq!(f.rows().last().unwrap().status, Status::Error);
        assert_eq!(f.data().fields[&3], Value::Bytes(b"one".to_vec()));
    }
}

#[test]
fn budgets_and_stop_end_the_rule_between_events() {
    for limit in 0..5 {
        let mut f = Fixture::new();
        match limit {
            0 => f.budget.turns = 1,
            1 => f.budget.steps_per_turn = 1,
            2 => f.budget.hops = 1,
            3 => f.budget.charge_limit = 2,
            _ => {}
        }
        let h = f.start();
        if limit == 0 {
            f.reply(json!({"text":"answer"}));
            f.run(Action::AddMessage("more".into(), 0));
        } else {
            let id = f.reply(json!({"text":"","calls":[{"name":"edit","input":"one","handle":h}]}));
            f.run(Action::Dispatch(id)).unwrap();
        }
        if limit == 4 {
            f.run(Action::Stop).unwrap();
        } else {
            assert!(f.run(Action::Fire(vec![], 0)).unwrap().outbox.is_empty());
        }
        assert_eq!(f.rows().last().unwrap().status, Status::Stopped);
        assert!(f.run(Action::Fire(vec![], 0)).is_none());
    }
}

#[test]
fn stop_consumes_a_late_response_without_restarting_the_rule() {
    let mut f = Fixture::new();
    f.start();
    let id = f.record(json!({"text":"late","calls":[{"name":"send","input":"never"}]}));
    f.run(Action::Stop).unwrap();
    f.restart();
    recover(f.outbox.as_mut().unwrap(), id, &f.sinks).unwrap();
    let report = f.run(Action::Receive).unwrap();
    assert_eq!(report.handler_row_writes, 0);
    assert!(report.outbox.is_empty());
    assert!(f.run(Action::Receive).is_none());
    assert_eq!(f.rows()[1].status, Status::Stopped);
    assert!(f.run(Action::Fire(vec![], 0)).is_none());
}

#[test]
fn sibling_calls_share_the_hop_limit() {
    let mut f = Fixture::new();
    f.budget.hops = 1;
    f.start();
    f.reply(
        json!({"text":"","calls":[{"name":"send","input":"one"},{"name":"send","input":"two"}]}),
    );
    assert_eq!(f.rows().len(), 2);
    assert_eq!(f.rows()[1].status, Status::Stopped);
    assert!(f.queue().ready().unwrap().is_empty());
}

#[test]
fn earlier_read_controls_a_sibling_external_effect() {
    let mut f = Fixture::new();
    f.start();
    let second = f.reply(
        json!({"text":"","calls":[{"name":"read","input":""},{"name":"send","input":"task"}]}),
    );
    let first = f.rows()[2].id;
    f.run(Action::Dispatch(first)).unwrap();
    f.restart();
    let denied = f.run(Action::Dispatch(second)).unwrap();
    assert!(denied.outbox.is_empty());
    assert_eq!(f.rows().last().unwrap().status, Status::Error);
}

#[test]
fn prompt_confidentiality_and_model_integrity_survive_outbox_delivery() {
    let mut f = Fixture::new();
    f.run(Action::AddMessage("private".into(), 5)).unwrap();
    f.fire();
    f.reply(json!({"text":"answer"}));
    let labels = LabelStore::open(f.queue().store()).unwrap();
    let row = f.rows().pop().unwrap();
    let class = labels.class_shape(row.label).unwrap();
    assert_eq!(class.integrity(), model().integrity);
    assert_eq!(class.confidentiality(), vec![vec![own()]]);
}
