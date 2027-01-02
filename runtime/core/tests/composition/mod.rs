use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_exec::{
    Datum, Refusal, Value,
    availability::{Reason, Unavailable},
    instances::{Field, Shape, owner},
    members::{Collection, Member},
};
use commonfabric_core_ir::{
    identity::{Derivation, Id, IdentityKey, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::schema::key::Kind;

fn id(n: u32) -> Id {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Id::from_bytes(bytes)
}

fn shape(field: u32) -> Shape {
    Shape {
        fields: [(FieldId(field), Field::required(Kind::Int))].into(),
        ..Default::default()
    }
}

#[test]
fn t_data_10_matches_permanent_ids_and_rejects_incompatible_contracts() {
    let mut required = shape(1);
    required.allow_skip = true;
    required
        .fields
        .insert(FieldId(2), Field::required(Kind::Bool));
    let mut source = shape(3);
    source.allow_skip = true;
    source
        .fields
        .insert(FieldId(2), Field::required(Kind::Bool));
    assert_eq!(required.bind(&source), Err(Refusal::InvalidInput));
    source.fields.insert(FieldId(1), Field::required(Kind::Int));
    let fields = required.bind(&source).unwrap();
    assert_eq!(fields[&FieldId(1)], FieldId(1));
    assert_eq!(fields[&FieldId(2)], FieldId(2));
    source.allow_skip = false;
    assert!(required.bind(&source).is_ok());
    source.allow_skip = true;
    required.allow_skip = false;
    assert!(required.bind(&source).is_err());
    required.allow_skip = true;
    source.fields.get_mut(&FieldId(1)).unwrap().optional = true;
    assert!(required.bind(&source).is_err());
    source
        .fields
        .insert(FieldId(1), Field::required(Kind::Text));
    assert!(required.bind(&source).is_err());
}

#[test]
fn t_data_6_12_22_one_evaluation_per_plan_preserves_order_and_isolates_failures() {
    for (size, plans) in [(50, 3), (500, 5), (1000, 10)] {
        let mut collection = Collection::new(shape(1));
        let member = |n| Member {
            instance: id(n),
            plan: PlanHash([(n % plans) as u8; 32]),
        };
        assert!(collection.add(id(0), member(0), &shape(2)).is_err());
        for n in 0..size {
            collection.add(id(n), member(n), &shape(1)).unwrap();
        }
        let labels = LabelDictionary::new();
        let mut calls = BTreeSet::new();
        let rows = collection.read(&labels, |plan, fields, ids| {
            assert!(calls.insert(plan));
            assert_eq!(fields[&FieldId(1)], FieldId(1));
            Ok(ids
                .iter()
                .filter(|&&i| i != id(7))
                .map(|&i| {
                    let value = if i == id(2) {
                        Err(Unavailable {
                            label: labels.public(),
                            reason: Reason::Refused,
                        })
                    } else {
                        Ok(i)
                    };
                    (i, value)
                })
                .collect())
        });
        assert_eq!(calls.len(), plans as usize);
        assert_eq!(rows.len(), size as usize);
        for (n, row) in rows.into_iter().enumerate() {
            match n {
                2 => assert_eq!(row.unwrap_err().reason, Reason::Refused),
                7 => assert_eq!(row.unwrap_err().reason, Reason::Syncing),
                _ => assert_eq!(row.unwrap(), id(n as u32)),
            }
        }
    }
}

#[test]
fn t_data_8_15_derived_owners_use_row_pair_or_group_identity() {
    let space = SpaceIdentity::new(&[17; 32]);
    let site = SiteId([1; 32]);
    let trace = |identity, from| owner(&space, &identity, from);
    let input = ElementIdentity::Input { from: NodeId(0) };
    assert_eq!(trace(input, Derivation::Input(id(5))), Ok(id(5)));
    let join = |left, right| {
        trace(
            ElementIdentity::Join {
                left: NodeId(1),
                right: NodeId(2),
                site,
            },
            Derivation::Join {
                left: id(left),
                right: Some(id(right)),
            },
        )
        .unwrap()
    };
    assert_eq!(join(1, 2), join(1, 2));
    assert_ne!(join(1, 2), join(2, 1));
    let group = |value| {
        trace(
            ElementIdentity::Group {
                key: FunctionId(0),
                site,
            },
            Derivation::Group(IdentityKey::Integer(value)),
        )
        .unwrap()
    };
    assert_eq!(group(5), group(5));
    assert_ne!(group(5), group(6));
    assert!(trace(ElementIdentity::Untraced, Derivation::Input(id(1))).is_err());
}

use commonfabric_core_exec::{Reference, Row, RowKey, World, cfc::Session, sources::Access};
use commonfabric_core_kernel::{Atom, Clearance, Label, MemoPosition, TimedLabel, make_principal};

#[cfg(not(target_arch = "wasm32"))]
mod durable;

const REL: RelationId = RelationId(9);
const FIELD: FieldId = FieldId(2);
const LINEAGE: LineageId = LineageId([1; 32]);

fn plan(field: FieldId) -> ExecutablePlan {
    let ty = FieldType {
        ty: TypeId(0),
        optional: true,
        requires_integrity: None,
    };
    let fields = [(
        field,
        FieldDef {
            ty: ty.clone(),
            nested_path: None,
            storage: StorageClass::Column,
            default: None,
            floor: None,
            write_ceiling: None,
        },
    )]
    .into();
    let relation = RelationDef {
        row_type: TypeId(1),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields,
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: [(
            SearchIndexId(1),
            IndexDef::Ordered {
                keys: vec![
                    OrderKey {
                        column: OrderColumn::Field { field },
                        direction: Direction::Ascending,
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
            },
        )]
        .into(),
        source: RelationSource::Stored,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Row {
                fields: [(field, ty)].into(),
            },
            TypeDef::Opaque,
        ],
        relations: [(REL, relation)].into(),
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

fn session(public: &TimedLabel, granted: bool, position: MemoPosition) -> Session {
    let facts = if granted {
        vec![Atom::User("alice".into())]
    } else {
        vec![]
    };
    Session::authenticated(
        Text::from("alice"),
        public.clone(),
        Clearance::new(&make_principal(0, &facts), &[], position, None),
        vec![],
        vec![],
        0,
    )
}

fn private(labels: &mut LabelDictionary) -> TimedLabel {
    labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            integrity: vec![],
        })
        .unwrap()
}

fn key(n: u32) -> RowKey {
    RowKey {
        relation: REL,
        id: id(n),
    }
}

fn reference(n: u32, label: &TimedLabel) -> Datum {
    Datum::new(
        Value::Reference(Reference::Field {
            row: key(n),
            field: FIELD,
            writable: true,
        }),
        label.clone(),
    )
}

fn world(field: FieldId, public: &TimedLabel) -> World {
    World {
        existence: [(REL, public.clone())].into(),
        field_labels: [((REL, field), public.clone())].into(),
        rows: [(
            key(1),
            Row {
                existence: public.clone(),
                fields: [(field, Datum::new(Value::Int(0), public.clone()))].into(),
            },
        )]
        .into(),
        ..Default::default()
    }
}

#[test]
fn t_data_4_5_21_rechecks_grants_and_retains_the_label_of_a_private_choice() {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let secret = private(&mut labels);
    let mut world = world(FIELD, &public);
    let plan = plan(FIELD);
    let viewer = session(&public, true, Default::default());
    let choice = reference(1, &secret);
    let mut access = Access {
        world: &world,
        session: &viewer,
        plan: &plan,
        labels: &mut labels,
    };
    let value = access.dereference(&choice).unwrap().unwrap();
    assert_eq!(value.label, secret);
    assert!(matches!(
        access.copy(&value, &public),
        Err(Refusal::Denied(_))
    ));
    let draft = Datum::new(Value::Text(Text::from("draft")), public.clone());
    assert_eq!(access.copy(&draft, &public), Ok(draft.clone()));
    let preference = access.copy(&value, &secret).unwrap();
    world
        .rows
        .get_mut(&key(1))
        .unwrap()
        .fields
        .insert(FIELD, preference);
    let link = reference(1, &public);
    assert!(
        Access {
            world: &world,
            session: &viewer,
            plan: &plan,
            labels: &mut labels
        }
        .dereference(&link)
        .is_ok()
    );
    let changed = MemoPosition {
        policy: 0,
        grants: 1,
    };
    labels.advance_positions(changed).unwrap();
    let revoked = session(&public, false, changed);
    let mut access = Access {
        world: &world,
        session: &revoked,
        plan: &plan,
        labels: &mut labels,
    };
    assert!(matches!(access.dereference(&link), Err(Refusal::Denied(_))));
    assert_eq!(
        access.binding(Some(&link)).unwrap_err().reason,
        Reason::Refused
    );
    assert!(matches!(
        access.dereference(&choice),
        Err(Refusal::Denied(_))
    ));
}

#[test]
fn t_data_11_14_20_absent_row_empty_value_and_missing_binding_are_distinct() {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let viewer = session(&public, true, Default::default());
    let plan = plan(FIELD);
    let mut world = world(FIELD, &public);
    let vote = reference(1, &public);
    let read = |world: &World, labels: &mut LabelDictionary| {
        Access {
            world,
            labels,
            session: &viewer,
            plan: &plan,
        }
        .binding(Some(&vote))
        .unwrap()
    };
    assert_eq!(*read(&world, &mut labels).unwrap().value, Value::Int(0));
    let mut access = Access {
        world: &world,
        session: &viewer,
        plan: &plan,
        labels: &mut labels,
    };
    assert_eq!(access.binding(None).unwrap_err().reason, Reason::Syncing);
    world.rows.get_mut(&key(1)).unwrap().fields.clear();
    assert_eq!(*read(&world, &mut labels).unwrap().value, Value::Undefined);
    let removed = world.rows.remove(&key(1)).unwrap();
    world.rows.insert(key(2), removed);
    assert_eq!(read(&world, &mut labels), None);
}

#[test]
fn t_data_16_external_payloads_remain_opaque_through_storage() {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let plan = plan(FIELD);
    let world = world(FIELD, &public);
    let viewer = session(&public, true, Default::default());
    let mut access = Access {
        world: &world,
        session: &viewer,
        plan: &plan,
        labels: &mut labels,
    };
    for origin in ["import", "connector", "argument"] {
        let bytes = format!(r#"{{"row":"{}","field":2,"origin":"{origin}"}}"#, id(1)).into_bytes();
        let payload = Datum::new(Value::Opaque(Bytes(bytes.clone())), public.clone());
        let stored =
            commonfabric_core_exec::client::encode_field(&plan, TypeId(2), &payload).unwrap();
        assert_eq!(
            stored,
            commonfabric_core_store::schema::Value::Opaque(bytes)
        );
        assert_eq!(access.dereference(&payload), Err(Refusal::InvalidInput));
    }
}

#[test]
fn t_data_14_recursive_shape_batches_levels_and_visits_each_row_once() {
    let mut calls = Vec::new();
    let result = commonfabric_core_exec::sources::recursive([key(1), key(1)], 3, |keys| {
        calls.push(keys.to_vec());
        Ok(keys
            .iter()
            .map(|k| {
                (
                    k.clone(),
                    if k == &key(1) {
                        vec![key(2), key(3)]
                    } else {
                        vec![key(1), key(3)]
                    },
                )
            })
            .collect())
    })
    .unwrap();
    assert_eq!(result, vec![key(1), key(2), key(3)]);
    assert_eq!(calls, vec![vec![key(1)], vec![key(2), key(3)]]);
}

use commonfabric_core_exec::{
    eval::Evaluator,
    runtime::{Destination, Staged, WritePolicy},
};

fn writable(world: &mut World, ceiling: &TimedLabel) {
    world.destinations.insert(
        Destination::Field(REL, FIELD),
        WritePolicy {
            ceiling: ceiling.clone(),
            integrity: None,
        },
    );
}

fn handler_plan() -> ExecutablePlan {
    let mut plan = plan(FIELD);
    let required = |ty| FieldType {
        ty: TypeId(ty),
        optional: false,
        requires_integrity: None,
    };
    plan.types[1] = TypeDef::Row {
        fields: [(FIELD, required(0))].into(),
    };
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .ty = required(0);
    plan.types.extend([
        TypeDef::Unit,
        TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: TypeId(1),
                field: FIELD,
            },
        },
        TypeDef::Row {
            fields: [(FieldId(1), required(0))].into(),
        },
        TypeDef::Signature {
            parameters: vec![TypeId(5), TypeId(4)],
            result: TypeId(3),
        },
    ]);
    let mut effects = EffectSummary::default();
    effects
        .reads
        .through_parameters
        .insert(ParameterId(1), [FIELD].into());
    effects
        .writes_through_parameters
        .insert(ParameterId(1), [FIELD].into());
    plan.functions.push(Function {
        signature: TypeId(6),
        kind: FunctionKind::Handler,
        locals: vec![],
        calls: BTreeSet::new(),
        result_label: LabelExpr::Dynamic,
        effects: effects.clone(),
        body: Block {
            parameters: vec![TypeId(5), TypeId(4)],
            result: None,
            instructions: vec![
                Instruction {
                    result: Some(TypeId(0)),
                    operation: Operation::RowGet {
                        row: ValueId(0),
                        field: FieldId(1),
                    },
                },
                Instruction {
                    result: Some(TypeId(0)),
                    operation: Operation::FieldGet {
                        reference: ValueId(1),
                    },
                },
                Instruction {
                    result: None,
                    operation: Operation::FieldSet {
                        reference: ValueId(1),
                        value: ValueId(2),
                    },
                },
            ],
            exit: Exit::Return { value: None },
        },
    });
    plan.inputs.insert(
        InputId(2),
        InputDef {
            wish: None,
            scope: None,
            ty: TypeId(4),
            kind: InputKind::Reference {
                reads: [FIELD].into(),
                writes: [FIELD].into(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    plan.handlers.insert(
        HandlerId(0),
        HandlerDef {
            function: FunctionId(0),
            argument_row_type: TypeId(5),
            result: TypeId(3),
            state: [(ParameterId(1), InputId(2))].into(),
            exported_verb: None,
            bound: false,
            effects,
        },
    );
    plan
}

fn handler(
    plan: &ExecutablePlan,
    world: &World,
    session: &Session,
    labels: &mut LabelDictionary,
    link: &Datum,
    value: Datum,
) -> Result<Vec<Staged>, Refusal> {
    let verified = commonfabric_core_verify::verify_plan(plan).unwrap();
    let event = Datum::new(Value::Record([(1, value)].into()), labels.public());
    Evaluator::new(
        &verified,
        world,
        session,
        &SpaceIdentity::new(&[1; 32]),
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .handler(HandlerId(0), vec![event, link.clone()], 1, labels, 100000)
}

#[test]
fn t_data_4_21_handler_and_view_recheck_access_and_admit_only_fitting_copies() {
    use commonfabric_core_exec::sources::{Origin, Window};
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let secret = private(&mut labels);
    let mut world = world(FIELD, &public);
    writable(&mut world, &public);
    let plan = handler_plan();
    let link = reference(1, &public);
    let alice = session(&public, true, Default::default());
    let value = Datum::new(Value::Int(3), public.clone());
    assert_eq!(
        handler(&plan, &world, &alice, &mut labels, &link, value.clone())
            .unwrap()
            .len(),
        1
    );
    let refused = handler(
        &plan,
        &world,
        &alice,
        &mut labels,
        &link,
        Datum::new(Value::Int(3), secret.clone()),
    );
    #[cfg(not(target_arch = "wasm32"))]
    assert!(
        matches!(refused, Err(Refusal::Observed(reason)) if reason.class() == commonfabric_core_store::schema::outcome::ReasonClass::Label)
    );
    #[cfg(target_arch = "wasm32")]
    assert_eq!(refused, Err(Refusal::Unavailable));
    world.rows.get_mut(&key(1)).unwrap().existence = secret;
    let changed = MemoPosition {
        policy: 0,
        grants: 1,
    };
    labels.advance_positions(changed).unwrap();
    let revoked = session(&public, false, changed);
    // The handler cannot distinguish the hidden target from a removed row.
    assert_eq!(
        handler(&plan, &world, &revoked, &mut labels, &link, value),
        Err(Refusal::Missing)
    );
    let mut access = Access {
        world: &world,
        session: &revoked,
        plan: &plan,
        labels: &mut labels,
    };
    let mut window = Window {
        access: &mut access,
        relation: REL,
        inputs: &[(InputId(1), link)].into(),
        computed: &BTreeMap::new(),
    };
    assert_eq!(
        Origin::Bound(InputId(1))
            .read(&mut window, &[id(1)])
            .unwrap_err()
            .reason,
        Reason::Refused
    );
}

#[test]
fn t_data_20_editing_the_input_replaces_only_changed_derived_mentions() {
    use commonfabric_core_exec::kept::{Change, Element, flat_map};
    let space = SpaceIdentity::new(&[3; 32]);
    let site = SiteId([12; 32]);
    let note = |value| Some(Element { id: id(1), value });
    let change = Change {
        before: note("@a and @b"),
        after: note("@b and @c"),
    };
    let mentions = flat_map(
        &change,
        &space,
        site,
        |_, text| {
            Ok(text
                .split_whitespace()
                .filter(|word| word.starts_with('@'))
                .map(|word| word.encode_utf16().collect::<Vec<_>>())
                .collect())
        },
        |word| Ok(IdentityKey::String(word)),
    )
    .unwrap();
    assert_eq!(mentions.len(), 3);
    let retained = mentions
        .iter()
        .find(|c| c.before.is_some() && c.after.is_some())
        .unwrap();
    let name = Text::from("@b").to_utf16();
    let trace = ElementIdentity::SubKey {
        from: NodeId(0),
        key: FunctionId(0),
        site,
    };
    let expected = owner(
        &space,
        &trace,
        Derivation::SubKey {
            input: id(1),
            key: IdentityKey::String(&name),
        },
    )
    .unwrap();
    assert_eq!(retained.before.as_ref().unwrap().id, expected);
    assert_eq!(retained.after.as_ref().unwrap().id, expected);
    assert_eq!(mentions.iter().filter(|c| c.before.is_none()).count(), 1);
    assert_eq!(mentions.iter().filter(|c| c.after.is_none()).count(), 1);
}

#[test]
fn t_data_14_a_handler_omitting_a_field_preserves_an_empty_string() {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let viewer = session(&public, true, Default::default());
    let mut world = world(FIELD, &public);
    writable(&mut world, &public);
    let mut plan = handler_plan();
    let text = FieldId(4);
    plan.types.push(TypeDef::String);
    let mut column = plan.relations[&REL].fields[&FIELD].clone();
    column.ty.ty = TypeId(7);
    column.ty.optional = true;
    let TypeDef::Row { fields } = &mut plan.types[1] else {
        panic!()
    };
    fields.insert(text, column.ty.clone());
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .insert(text, column);
    let empty = Datum::new(Value::Text(Text::from("")), public.clone());
    world
        .rows
        .get_mut(&key(1))
        .unwrap()
        .fields
        .insert(text, empty.clone());
    world.field_labels.insert((REL, text), public.clone());
    let changes = handler(
        &plan,
        &world,
        &viewer,
        &mut labels,
        &reference(1, &public),
        Datum::new(Value::Int(9), public.clone()),
    )
    .unwrap();
    commonfabric_core_exec::runtime::apply_rows(&mut world, &changes, &[]);
    let field = Datum::new(
        Value::Reference(Reference::Field {
            row: key(1),
            field: text,
            writable: false,
        }),
        public.clone(),
    );
    let mut access = Access {
        world: &world,
        labels: &mut labels,
        plan: &plan,
        session: &viewer,
    };
    assert_eq!(access.dereference(&field), Ok(Some(empty)));
    assert_eq!(
        *access
            .dereference(&reference(1, &public))
            .unwrap()
            .unwrap()
            .value,
        Value::Int(9)
    );
}
