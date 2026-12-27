//! Exercises verified installation and the actual first-delivery encoder.
#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;

use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    protocol::{FirstMessage, SubscribeMessage, ViewWindow},
    queue::{CoreRead, SpaceCore, ViewReply},
    session::{ActingSession, SessionId},
};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::PrincipalId,
    labels::LabelStore,
    schema::{RelationKey, Value},
    sequencer::Sequencer,
};
use fixture::*;
use serde_json::json;
use std::{fs, path::Path, sync::Arc};

fn actor() -> ActingSession {
    ActingSession {
        id: SessionId(1),
        principal: PrincipalId(SigningKey::from_seed(&[7; 32]).did().digest()),
    }
}

fn assets(dir: &Path, plans: &[ExecutablePlan]) -> Arc<PlanAssets> {
    let paths = plans
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let path = dir.join(format!("{i}.plan"));
            fs::write(&path, encode_executable(p).unwrap()).unwrap();
            path
        })
        .collect::<Vec<_>>();
    Arc::new(PlanAssets::load(&paths).unwrap())
}

fn first(
    core: &mut ExecSpaceCore,
    store: &mut Store,
    lineage: LineageId,
    held: Vec<[u8; 32]>,
) -> FirstMessage {
    let ViewReply::Delivery(first) = subscribe(core, store, lineage, held) else {
        panic!("Subscription refused")
    };
    first
}

fn subscribe(
    core: &mut ExecSpaceCore,
    store: &mut Store,
    lineage: LineageId,
    held: Vec<[u8; 32]>,
) -> ViewReply<FirstMessage> {
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let request = SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: vec![1; 32],
        instance: store
            .configured_instance(lineage)
            .unwrap()
            .as_bytes()
            .to_vec(),
        view: VIEW.0,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: held,
        positions: None,
        include_changes: false,
        session_values: vec![],
    };
    let mut labels = LabelStore::open(store).unwrap();
    core.prepare_view(store, &labels, actor(), &request)
        .unwrap();
    let sequencer = Sequencer::open(store, Default::default()).unwrap();
    let read = CoreRead {
        worlds: &mut Default::default(),
        sequencer: &sequencer,
        labels: &mut labels,
    };
    core.subscribe(read, actor(), request).unwrap()
}

#[test]
fn installs_shared_lineage_libraries_and_sends_only_unheld_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor().principal),
            Some(commonfabric_core_store::members::Role::Owner),
        )
        .unwrap();
    let mut root = fixture();
    let mut plans = Vec::new();
    for n in [1, 2] {
        let mut child = fixture();
        child.constants[0] = Constant::Value {
            ty: INT,
            value: Literal::Int { value: n.into() },
        };
        let hash = executable_hash(&child).unwrap();
        root.sub_plans.insert(
            SubPlanUseId(n),
            SubPlanUse {
                site: SiteId([n as u8 + 20; 32]),
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
            },
        );
        plans.push(child);
    }
    let lineage = root.header.lineage;
    let root_hash = executable_hash(&root).unwrap();
    let held = executable_hash(&plans[0]).unwrap();
    let other = executable_hash(&plans[1]).unwrap();
    let mut unrelated = fixture();
    unrelated.header.lineage = LineageId([9; 32]);
    let unrelated_hash = executable_hash(&unrelated).unwrap();
    plans.extend([root, unrelated]);
    let plans = assets(dir.path(), &plans);
    for _ in 0..2 {
        let mut core =
            ExecSpaceCore::new(plans.clone(), vec![actor().principal], Bootstrap::default());
        core.open(&mut store).unwrap();
        let bytes = first(&mut core, &mut store, lineage, vec![held.0])
            .dictionaries
            .plans;
        assert_eq!(&bytes[..4], &2u32.to_le_bytes());
        for hash in [root_hash, other] {
            assert!(bytes.windows(32).any(|w| w == hash.0));
        }
        assert!(!bytes.windows(32).any(|w| w == unrelated_hash.0));
    }
}

#[test]
fn seeds_plan_typed_records_with_independent_field_numbers_and_rejects_wrong_types() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture();
    let record = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Record {
        fields: [(37, field(INT)), (13, field(INT)), (42, field(INT))].into(),
    });
    let row = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(FieldId(91), field(record))].into(),
    });
    let mut relation = plan.relations[&REL].clone();
    relation.row_type = row;
    let mut column = relation.fields.remove(&KEY).unwrap();
    column.ty = field(record);
    relation.fields.insert(FieldId(91), column);
    plan.relations.insert(RelationId(7), relation);
    let plans = assets(dir.path(), &[plan.clone()]);
    for (name, value) in [("invalid", json!("oops")), ("valid", json!(99))] {
        let seed = serde_json::from_value(
            json!({"rows":[{"relation":7,"fields":{"91":{"13":2,"37":value,"42":4}}}]}),
        )
        .unwrap();
        let mut core = ExecSpaceCore::new(plans.clone(), vec![actor().principal], seed);
        let mut store = Store::open(dir.path().join(name)).unwrap();
        let result = core.open(&mut store);
        if name == "invalid" {
            assert!(result.is_err());
            continue;
        }
        result.unwrap();
        core.open(&mut store).unwrap();
        let rows = store
            .reader()
            .unwrap()
            .read(|s| {
                s.scan_relation(RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(7),
                })
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].fields[&91],
            Value::Record(
                [
                    (13, Value::Int(2)),
                    (37, Value::Int(99)),
                    (42, Value::Int(4))
                ]
                .into()
            )
        );
    }
}

#[test]
fn a_predictable_create_keeps_only_the_requested_window_as_history_grows() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture();
    assert!(matches!(
        scan_template(&mut plan, REL, ROW).prediction,
        Prediction::Predict { .. }
    ));
    let lineage = plan.header.lineage;
    let plans = assets(dir.path(), &[plan.clone()]);
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor().principal),
            Some(commonfabric_core_store::members::Role::Owner),
        )
        .unwrap();
    store.install_plan(&plan).unwrap();
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let indexes = store.indexes(relation).unwrap();
    let mut initial = None;
    let mut start = 0u32;
    for end in [10u32, 100, 1000] {
        store
            .write(|w| {
                for n in start..end {
                    let mut id = [0; 32];
                    id[..4].copy_from_slice(&n.to_be_bytes());
                    w.upsert(
                        relation,
                        &Row {
                            id,
                            partition: 0,
                            owner: [4; 32],
                            issuer: None,
                            labels: Default::default(),
                            expiry: None,
                            version: 0,
                            occurrence: None,
                            fields: [(KEY.0, Value::Int(n.into()))].into(),
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                        },
                    )?;
                }
                Ok(())
            })
            .unwrap();
        start = end;
        let mut core =
            ExecSpaceCore::new(plans.clone(), vec![actor().principal], Bootstrap::default());
        core.open(&mut store).unwrap();
        let reply = first(&mut core, &mut store, lineage, vec![]);
        assert_eq!(&reply.rows[..4], &[0; 4]);
        assert_eq!(reply.support_rows, vec![0; 4]);
        assert!(reply.rows.len() > 4);
        assert_eq!(
            initial.get_or_insert_with(|| reply.rows.clone()),
            &reply.rows
        );
    }
}

fn member_reader(dir: &Path) -> (ExecSpaceCore, Store, LineageId) {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let input = InputId(9);
    let interface = InterfaceId(17);
    plan.interface.requires.insert(
        interface,
        MinimumInterface {
            inputs: Default::default(),
            outputs: [(
                ExportFieldId(KEY.0),
                ContractField {
                    name: ExportName {
                        current: "metric".into(),
                        former: Default::default(),
                    },
                    ty: field(INT),
                },
            )]
            .into(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        },
    );
    let instance = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Instance { interface },
    });
    let members = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Members { interface },
    });
    plan.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: members,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    let query = plan.queries.get_mut(&QueryId(1)).unwrap();
    query.nodes = vec![
        QueryNode {
            row_type: instance,
            operator: Operator::Input {
                input,
                arguments: Default::default(),
            },
        },
        QueryNode {
            row_type: ROW,
            operator: Operator::Members {
                from: QueryEdge {
                    node: NodeId(0),
                    row_type: instance,
                },
                interface,
            },
        },
    ];
    query.parameters.clear();
    query.output.node = NodeId(1);
    query.identity = ElementIdentity::Untraced;
    query.inputs = [
        ViewInput::Binding { input },
        ViewInput::Members {
            collection: CollectionSource::Binding { input },
            interface,
        },
    ]
    .into();
    plan.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    let lineage = plan.header.lineage;
    let plans = assets(dir, &[plan]);
    let seed = serde_json::from_value(json!({"members":{"9":{"collection":vec![8;32],"order":0}}}))
        .unwrap();
    let mut core = ExecSpaceCore::new(plans, vec![actor().principal], seed);
    let mut store = Store::open(dir.join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor().principal),
            Some(commonfabric_core_store::members::Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    (core, store, lineage)
}

#[test]
fn remote_members_read_the_installed_interface_in_occurrence_order() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::{
        instances::{InterfaceCell, InterfaceRow, Labeled},
        schema::key::Kind,
    };
    let dir = tempfile::tempdir().unwrap();
    let (mut core, mut store, lineage) = member_reader(dir.path());
    store
        .write(|w| {
            for n in [1u8, 2] {
                w.put_interface(
                    Id::from_bytes([8; 32]),
                    Id::from_bytes([n; 32]),
                    &InterfaceRow {
                        instance: [42; 32],
                        plan: [7; 32],
                        existence: 0,
                        allow_skip: false,
                        fields: [(
                            KEY.0,
                            InterfaceCell::Value(Labeled {
                                label: 0,
                                value: Value::Int(9 - n as i64),
                            }),
                        )]
                        .into(),
                    },
                    &[(KEY, Kind::Int)].into(),
                    &[],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let response = first(&mut core, &mut store, lineage, vec![]);
    let at = |n| {
        response
            .rows
            .windows(32)
            .position(|w| w == [n; 32])
            .unwrap()
    };
    assert!(at(2) < at(1));
}

#[test]
fn stored_member_order_requires_current_source_clearance() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::{
        instances::{Instance, InterfaceSource},
        schema::key::Kind,
    };
    for hidden in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, mut store, lineage) = member_reader(dir.path());
        let relation = RelationKey {
            lineage,
            relation: REL,
        };
        let indexes = store.indexes(relation).unwrap();
        let private = LabelStore::open(&store)
            .unwrap()
            .intern_labels(
                &mut store,
                &[Label {
                    confidentiality: vec![vec![Atom::User("other".into())]],
                    ..Default::default()
                }],
            )
            .unwrap()[0];
        store
            .write(|w| {
                let mut row = Row {
                    id: [5; 32],
                    owner: actor().principal.0,
                    partition: 0,
                    issuer: None,
                    expiry: None,
                    version: 0,
                    occurrence: None,
                    labels: Default::default(),
                    reference_labels: Default::default(),
                    field_labels: Default::default(),
                    fields: [(KEY.0, Value::Int(42))].into(),
                    visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                };
                w.upsert(relation, &row)?;
                let member = Instance {
                    id: Id::from_bytes([42; 32]),
                    plan: PlanHash([7; 32]),
                    lineage,
                    owner: None,
                };
                w.project_interface(
                    Id::from_bytes([8; 32]),
                    member.id,
                    &member,
                    InterfaceSource {
                        lineage: lineage.0,
                        relation: REL.0,
                        row: row.id,
                        columns: [(KEY.0, KEY.0)].into(),
                    },
                    &[(KEY, Kind::Int)].into(),
                )?;
                // The packed occurrence still carries the old public class.
                if hidden {
                    row.field_labels.insert(KEY.0, private);
                }
                w.upsert(relation, &row)
            })
            .unwrap();
        let reply = subscribe(&mut core, &mut store, lineage, vec![]);
        assert_eq!(matches!(reply, ViewReply::Refusal(_)), hidden);
    }
}

#[test]
fn resolves_typed_principal_and_row_references_per_partition() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture();
    let principal = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Principal);
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(FieldId(11), field(principal)), (FieldId(28), field(REF))].into(),
    });
    let mut relation = plan.relations[&REL].clone();
    relation.row_type = ty;
    relation.scope = Scope::PerUser;
    let col = relation.fields.remove(&KEY).unwrap();
    for (id, ty) in [(11, principal), (28, REF)] {
        relation.fields.insert(
            FieldId(id),
            FieldDef {
                ty: field(ty),
                ..col.clone()
            },
        );
    }
    plan.relations.insert(RelationId(9), relation);
    let plans = assets(dir.path(), &[plan.clone()]);
    let seed = serde_json::from_value(json!({"rows":[
        {"relation":0,"each_principal":true,"fields":{"0":5}},
        {"relation":9,"fields":{"11":{"context":"principal"},"28":{"row":0}},"attest":[28]}
    ]}))
    .unwrap();
    let principals = vec![
        actor().principal,
        PrincipalId(SigningKey::from_seed(&[19; 32]).did().digest()),
    ];
    let mut core = ExecSpaceCore::new(plans, principals, seed);
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor().principal),
            Some(commonfabric_core_store::members::Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    let read = |relation| {
        store
            .reader()
            .unwrap()
            .read(|s| {
                s.scan_relation(RelationKey {
                    lineage: plan.header.lineage,
                    relation,
                })
            })
            .unwrap()
    };
    let targets = read(REL);
    let rows = read(RelationId(9));
    assert_eq!(rows.len(), 2);
    assert_eq!(targets.len(), 2);
    assert_ne!(rows[0].fields[&11], rows[1].fields[&11]);
    for row in rows {
        let target = targets.iter().find(|t| t.owner == row.owner).unwrap();
        assert_eq!(row.fields[&28], Value::Ref(target.id));
        assert_ne!(row.field_labels[&28], 0);
    }
}

#[test]
fn initial_projection_withholds_private_component_values_and_keeps_public_text() {
    use commonfabric_core_kernel::{Atom, Label};

    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture();
    let text = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::String);
    let row = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(KEY, field(text))].into(),
    });
    let source = RelationId(7);
    let mut relation = plan.relations[&REL].clone();
    relation.row_type = row;
    relation.fields.get_mut(&KEY).unwrap().ty = field(text);
    plan.relations.insert(source, relation);
    scan_template(&mut plan, source, row);
    plan.queries
        .get_mut(&QueryId(1))
        .unwrap()
        .parameters
        .clear();
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    let hole = template.holes.get_mut(&HoleId(0)).unwrap();
    hole.ty = text;
    hole.sink = SinkClass::ComponentProperty {
        property: "value".into(),
    };
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    template.root = TemplateNode::Component {
        component: "cf-input".into(),
        properties: [("value".into(), Attribute::Hole { hole: HoleId(0) })].into(),
        events: Default::default(),
        children: vec![],
    };
    let lineage = plan.header.lineage;
    let plans = assets(dir.path(), &[plan.clone()]);
    let mut core = ExecSpaceCore::new(plans, vec![actor().principal], Bootstrap::default());
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor().principal),
            Some(commonfabric_core_store::members::Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: source,
    };
    let indexes = store.indexes(key).unwrap();
    let owner = SigningKey::from_seed(&[7; 32]).did().to_string();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            let private = tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(owner)]],
                ..Default::default()
            })?;
            for (id, text, class) in [(1, "withheld text", private), (2, "visible text", 0)] {
                tx.upsert_row(
                    key,
                    &Row {
                        id: [id; 32],
                        owner: actor().principal.0,
                        partition: 0,
                        issuer: None,
                        expiry: None,
                        version: 0,
                        occurrence: None,
                        labels: Default::default(),
                        reference_labels: Default::default(),
                        field_labels: [(KEY.0, class)].into(),
                        fields: [(KEY.0, Value::text(&Text::from(text)))].into(),
                        visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
    let delivery = first(&mut core, &mut store, lineage, vec![]);
    let contains = |s: &str| {
        let bytes = s
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        delivery
            .rows
            .windows(bytes.len())
            .any(|window| window == bytes)
    };
    assert!(contains("visible text"));
    assert!(!contains("withheld text"));
}
