//! Quick Capture through the messages relation, model connector and tool verbs.

use std::{collections::BTreeMap, path::Path};

use commonfabric_core_exec::outbox::{
    State,
    dialog::{
        Action, Budget, CallKind, Destination, Dialog, Message, Operation, RoleKind, Status, Tool,
    },
};
use commonfabric_core_ir::{identity::SiteId, plan::*};
use commonfabric_core_kernel::{
    Atom, IntegrityPattern,
    ref_writes::{ReferenceWrite, Requirement, Writer},
};
use commonfabric_core_server::{auth::did, connectors::model::ModelConnector};
use commonfabric_core_store::{
    binding::{Row, Store},
    outbox::Outbox,
    schema::{Index, RelationKey, Value},
    sequencer::BatchReport,
};
use commonfabric_core_workloads::PlanBuilder;
use serde_json::json;

use super::{
    figures::{self, Figures},
    peer::{CHUNKS, part},
    space::*,
};

const MESSAGES: RelationKey = RelationKey {
    lineage: LineageId([11; 32]),
    relation: RelationId(1),
};
const NOTES: RelationKey = RelationKey {
    relation: RelationId(2),
    ..MESSAGES
};
const NOTE: Id = [12; 32];

fn plan() -> ExecutablePlan {
    let mut builder = PlanBuilder::new(MESSAGES.lineage);
    let int = builder.ty(TypeDef::Int);
    let bytes = builder.ty(TypeDef::Bytes);
    let mut relations = BTreeMap::new();
    // The message codec uses byte fields for content, request, handles,
    // tool name, response ingress and target. The note has draft and title.
    for (key, columns) in [(MESSAGES, (0..12).collect::<Vec<_>>()), (NOTES, vec![3, 5])] {
        let fields: BTreeMap<_, _> = columns
            .into_iter()
            .map(|i| {
                (
                    FieldId(i),
                    FieldDef {
                        ty: FieldType {
                            ty: if matches!(i, 3 | 5 | 6 | 7 | 8 | 11) {
                                bytes
                            } else {
                                int
                            },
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
        let row_type = builder.ty(TypeDef::Row {
            fields: fields.iter().map(|(&id, f)| (id, f.ty.clone())).collect(),
        });
        relations.insert(
            key.relation,
            RelationDef {
                row_type,
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields,
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: Default::default(),
                source: RelationSource::Stored,
            },
        );
    }
    let mut plan = builder.finish();
    plan.relations = relations;
    plan
}

fn note(store: &Store) -> Row {
    store
        .reader()
        .unwrap()
        .read(|s| s.get(NOTES, &NOTE))
        .unwrap()
        .unwrap()
}

fn rows(dialog: &Dialog<'_>, out: &Outbox) -> Vec<Message> {
    dialog.messages(out.store()).unwrap()
}

fn act(dialog: &Dialog<'_>, out: &mut Outbox, n: u64, action: Action) -> Option<BatchReport> {
    let (handler, owner) = match action {
        Action::AddMessage(..) => (dialog.add, None),
        Action::Fire(..) => (dialog.rule, None),
        Action::Dispatch(id) => (10, Some(id)),
        Action::ApproveProposal(id) => (dialog.approve, Some(id)),
        Action::Stop => (dialog.stop, None),
        Action::Receive => unreachable!(),
    };
    let mut input = event(dialog.plan, 1_000_000 + n, handler, owner, 1);
    if let Action::ApproveProposal(id) = action {
        input.evidence = Some(id.to_vec());
    }
    let report = dialog.run(out, &check(&sinks()), input, action).unwrap();
    if let Some(r) = &report {
        assert_eq!(r.accepted, 1);
    }
    report
}

async fn deliver(
    dialog: &Dialog<'_>,
    out: Outbox,
    connector: &mut ModelConnector,
    streaming: bool,
    interrupt: bool,
) -> (Outbox, Figures) {
    let mut d = dispatcher(out);
    let [id] = d.outbox().ready().unwrap().try_into().unwrap();
    let pending = rows(dialog, d.outbox()).pop().unwrap();
    assert_eq!(pending.status, Status::Pending);
    assert_eq!(pending.request, Some(id));
    let mut figures = if streaming {
        figures::stream(&mut d, id, connector, interrupt).await
    } else {
        figures::json(&mut d, id, connector, 1).await
    };
    let mut out = open(d.into_store());
    assert_eq!(out.response(id).unwrap().unwrap().label, MODEL);
    assert_eq!(rows(dialog, &out).last().unwrap().status, Status::Pending);
    figures.receive(&mut out, |out| {
        let reply = response(out, id, dialog.plan, 1);
        dialog
            .run(out, &check(&sinks()), reply, Action::Receive)
            .unwrap()
            .unwrap()
    });
    let event = response(&out, id, dialog.plan, 1);
    assert!(
        dialog
            .run(&mut out, &check(&sinks()), event, Action::Receive)
            .unwrap()
            .is_none()
    );
    let messages = rows(dialog, &out);
    let settled = messages.iter().find(|r| r.id == pending.id).unwrap();
    assert_eq!(settled.status, Status::Settled);
    assert_eq!(settled.label, MODEL);
    if streaming {
        assert_eq!(settled.text, (0..CHUNKS).map(part).collect::<String>());
    }
    (out, figures)
}

pub async fn run(
    root: &Path,
    connector: &mut ModelConnector,
    approved: &mut Vec<String>,
) -> serde_json::Value {
    let path = root.join("dialog");
    let interrupt = !path.exists();
    let plan = plan();
    let hash = executable_hash(&plan).unwrap().0;
    let mut out = if interrupt {
        let mut store = install(&path, &plan);
        store
            .write(|w| {
                w.upsert(
                    NOTES,
                    &Row {
                        id: NOTE,
                        owner: INSTANCE,
                        partition: 0,
                        issuer: None,
                        expiry: None,
                        version: 0,
                        occurrence: None,
                        labels: Default::default(),
                        fields: Default::default(),
                        field_labels: Default::default(),
                        reference_labels: Default::default(),
                        visibility: [(Index::Owner, 0)].into(),
                    },
                )
            })
            .unwrap();
        open(store)
    } else {
        open(Store::open(&path).unwrap())
    };
    let trusted = model();
    let facts = [Atom::User(did(&USER.0)), team(), private()];
    let writers = [Writer {
        artifact: hash,
        symbol: 10,
    }];
    let floor = [IntegrityPattern::PolicyCertified {
        policy_id: Some("model".into()),
        enforcer: None,
    }];
    let requirement = Requirement {
        writers: &writers,
        floor: &[],
        visibility: &trusted,
    };
    let mut tools = BTreeMap::new();
    for (name, author, confirmation) in [
        ("createNote", false, false),
        ("publish", true, false),
        ("confirm", false, true),
    ] {
        let input_floor = if author { &[][..] } else { &floor[..] };
        let policy = ReferenceWrite {
            writer: writers[0],
            actor: &trusted,
            plan: &trusted,
            supplier: &trusted,
            field: Requirement {
                floor: input_floor,
                ..requirement
            },
            reference: requirement,
            input_floor,
            input_visibility: &trusted,
            supplier_env: Default::default(),
            env: Default::default(),
        };
        tools.insert(
            name.into(),
            Tool {
                handler: 10,
                confirmation,
                operation: Operation::Write {
                    relation: NOTES,
                    field: if author { 5 } else { 3 },
                    policy: Box::new(policy),
                    ceiling: &trusted,
                    require_author: author,
                },
            },
        );
    }
    let dialog = Dialog {
        instance: INSTANCE,
        plan: hash,
        relation: MESSAGES,
        principal: USER,
        facts: &facts,
        ceiling: trusted.confidentiality.clone(),
        system: "Organize captured text into notes.".into(),
        model: Destination {
            sink: SINK,
            site: SiteId([13; 32]),
            receiver: 20,
            expires_at_ms: 100_000,
        },
        budget: Budget {
            turns: 6,
            steps_per_turn: 4,
            hops: 8,
            charge_per_request: 1,
            charge_limit: 10,
        },
        tools,
        add: 1,
        rule: 2,
        stop: 3,
        approve: 4,
        subject: did,
        verify_gesture: |e, p| (e.evidence.as_deref() == Some(&p.id)).then_some(AUTHOR),
    };
    let fire = || Action::Fire(vec![NOTE], 0);
    let add = |s: &str| Action::AddMessage(s.into(), TEAM);
    if interrupt {
        act(&dialog, &mut out, 1, add("Hello")).unwrap();
        act(&dialog, &mut out, 2, fire()).unwrap();
    } else {
        let pending = out.ready().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            out.request(pending[0]).unwrap().unwrap().state,
            State::Reserved
        );
        assert!(act(&dialog, &mut out, 3, fire()).is_none());
    }
    let (mut out, recovered) = deliver(&dialog, out, connector, true, interrupt).await;
    assert_eq!(rows(&dialog, &out).len(), 2);
    act(&dialog, &mut out, 4, add("File notes")).unwrap();
    act(&dialog, &mut out, 5, fire()).unwrap();
    let (mut out, calls) = deliver(&dialog, out, connector, false, false).await;
    let messages = rows(&dialog, &out);
    let [draft, publish] = &messages[4..] else {
        panic!("expected two calls")
    };
    assert_eq!(draft.role, RoleKind::ToolCall);
    assert_eq!(draft.call.as_ref().unwrap().target, Some(NOTE));
    act(&dialog, &mut out, 6, Action::Dispatch(draft.id)).unwrap();
    assert!(act(&dialog, &mut out, 7, Action::Dispatch(draft.id)).is_none());
    assert_eq!(
        note(out.store()).fields[&3],
        Value::Bytes(b"Capture Log".to_vec())
    );
    assert_eq!(note(out.store()).field_labels[&3], MODEL);
    act(&dialog, &mut out, 8, Action::Dispatch(publish.id)).unwrap();
    assert_eq!(rows(&dialog, &out).last().unwrap().status, Status::Error);
    assert!(!note(out.store()).fields.contains_key(&5));

    act(&dialog, &mut out, 9, add("Ask me")).unwrap();
    act(&dialog, &mut out, 10, fire()).unwrap();
    let (mut out, confirmation) = deliver(&dialog, out, connector, false, false).await;
    let proposal = rows(&dialog, &out).pop().unwrap();
    assert_eq!(proposal.call.unwrap().kind, CallKind::Proposal);
    assert!(act(&dialog, &mut out, 11, Action::Dispatch(proposal.id)).is_none());
    let mut wrong = event(hash, 1_000_019, dialog.approve, Some(proposal.id), 1);
    wrong.evidence = Some(draft.id.to_vec());
    assert!(
        dialog
            .run(
                &mut out,
                &check(&sinks()),
                wrong,
                Action::ApproveProposal(proposal.id)
            )
            .is_err()
    );
    assert!(!note(out.store()).fields.contains_key(&5));
    act(&dialog, &mut out, 12, Action::ApproveProposal(proposal.id)).unwrap();
    assert_eq!(rows(&dialog, &out).last().unwrap().status, Status::Settled);
    assert!(!note(out.store()).fields.contains_key(&5));
    assert_eq!(note(out.store()).field_labels[&3], MODEL);
    assert_eq!(
        note(out.store()).fields[&3],
        Value::Bytes(b"Approved draft".to_vec())
    );
    act(&dialog, &mut out, 13, fire()).unwrap();
    let (mut out, streamed) = deliver(&dialog, out, connector, true, false).await;

    act(&dialog, &mut out, 14, add("Stop")).unwrap();
    act(&dialog, &mut out, 15, Action::Stop).unwrap();
    assert!(act(&dialog, &mut out, 16, fire()).is_none());
    act(
        &dialog,
        &mut out,
        17,
        Action::AddMessage("Secret".into(), PRIVATE),
    )
    .unwrap();
    assert!(
        act(&dialog, &mut out, 18, fire())
            .unwrap()
            .outbox
            .is_empty()
    );
    assert_eq!(
        rows(&dialog, &out).last().unwrap().text,
        "Model request refused"
    );
    assert!(out.ready().unwrap().is_empty());
    approved.extend(
        rows(&dialog, &out)
            .iter()
            .filter_map(|row| row.request)
            .map(|id| commonfabric_core_server::auth::hex(&id)),
    );
    assert_eq!(approved.len(), 4);
    dispatcher(out).dispatch(connector, 1).unwrap();
    json!({
        "stream": streamed,
        "restart": recovered,
        "tool_calls": calls,
        "proposal": confirmation,
        "model_write": "accepted",
        "author_only": "refused",
        "confirmed": "model",
        "private_prompt": "refused"
    })
}
