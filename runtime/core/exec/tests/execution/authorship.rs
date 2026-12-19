//! Exercises creation, replacement and erasure with per-write evidence.

use super::*;
use commonfabric_core_exec::{
    Reference,
    cfc::{Cause, diagnose},
    eval::EventOrigin,
    runtime::{Change, apply_rows},
};
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};

const RECORDS: RelationId = RelationId(1);
const POLICY: PolicyId = PolicyId(0);
const POST: HandlerId = HandlerId(1);
const EDIT: HandlerId = HandlerId(2);
const DELETE: HandlerId = HandlerId(3);
const CLEAR: HandlerId = HandlerId(4);

fn authored_plan(writers: &[HandlerId]) -> ExecutablePlan {
    let mut plan = fixture();
    let string = plan_type(&mut plan, TypeDef::String);
    let principal = plan_type(&mut plan, TypeDef::Principal);
    let optional = plan_type(&mut plan, TypeDef::Optional { value: principal });
    let by = FieldType {
        optional: true,
        ..field(principal)
    };
    let record = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(string)), (COUNT, by.clone())].into(),
        },
    );
    let reference = plan_type(
        &mut plan,
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: record },
        },
    );
    let atom = |kind, parameter| PolicyAtom {
        kind,
        parameters: vec![parameter],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let claim = atom(
        atom_kind::AUTHORED_BY,
        AtomParameter::Context {
            value: ContextValue::Principal,
        },
    );
    plan.policies.insert(
        POLICY,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::Atom {
                atom: claim.clone(),
            },
            authorship: Some(claim),
            represented_principal: None,
            authorized_writers: Some(Confidentiality {
                clauses: [PolicyClause {
                    alternatives: writers
                        .iter()
                        .map(|id| {
                            atom(
                                atom_kind::HANDLER,
                                AtomParameter::Int { value: id.0.into() },
                            )
                        })
                        .collect(),
                }]
                .into(),
            }),
        },
    );
    let mut relation = plan.relations[&REL].clone();
    relation.row_type = record;
    let column = |ty| FieldDef {
        ty,
        storage: StorageClass::Column,
        default: None,
        nested_path: None,
        floor: Some(POLICY),
        write_ceiling: Some(POLICY),
    };
    relation.fields = [(KEY, column(field(string))), (COUNT, column(by))].into();
    plan.relations.insert(RECORDS, relation);
    let input = InputId(0);
    plan.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: reference,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: [KEY, COUNT].into(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    for handler in [POST, EDIT, DELETE, CLEAR] {
        let mut f = plan.functions[1].clone();
        let mut h = plan.handlers[&HANDLER].clone();
        h.exported_verb = None;
        h.bound = false;
        h.argument_row_type = record;
        f.effects = Default::default();
        f.body.parameters = vec![record];
        f.body.instructions.clear();
        if handler == POST {
            f.effects.creates.insert(RECORDS);
            f.body.instructions.push(instruction(
                Some(reference),
                Operation::RowCreate {
                    relation: RECORDS,
                    site: SiteId([9; 32]),
                    record: ValueId(0),
                },
            ));
        } else {
            h.state.insert(ParameterId(1), input);
            f.body.parameters.push(reference);
            let mut writes = BTreeSet::from([KEY]);
            f.body.instructions.extend([
                instruction(
                    Some(string),
                    Operation::RowGet {
                        row: ValueId(0),
                        field: KEY,
                    },
                ),
                instruction(
                    None,
                    Operation::RowSet {
                        row: ValueId(1),
                        field: KEY,
                        value: ValueId(2),
                    },
                ),
            ]);
            f.effects.reads.relations.insert(RECORDS);
            f.effects.reads.fields.insert(FieldUse {
                relation: RECORDS,
                field: KEY,
            });
            if handler == CLEAR {
                writes.insert(COUNT);
                f.body.instructions.extend([
                    instruction(Some(optional), Operation::OptionalNone),
                    instruction(
                        None,
                        Operation::RowSet {
                            row: ValueId(1),
                            field: COUNT,
                            value: ValueId(3),
                        },
                    ),
                ]);
            }
            f.effects
                .writes_through_parameters
                .insert(ParameterId(1), writes);
        }
        f.signature = plan_type(
            &mut plan,
            TypeDef::Signature {
                parameters: f.body.parameters.clone(),
                result: UNIT,
            },
        );
        h.function = FunctionId(plan.functions.len() as u32);
        h.effects = f.effects.clone();
        plan.functions.push(f);
        plan.handlers.insert(handler, h);
    }
    plan
}

#[test]
fn reviewed_writers_stamp_each_change_and_owner_erasure_without_impersonation() {
    let plan = authored_plan(&[POST, EDIT, DELETE, CLEAR]);
    let verified = verify_plan(&plan).unwrap();
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut labels = LabelDictionary::new();
    let mut data = World::default();
    let mut target: Option<RowKey> = None;
    for (handler, actor, text, allowed) in [
        (POST, "author", "first", true),
        (EDIT, "other", "blocked", false),
        (EDIT, "author", "revision", true),
        (DELETE, "author", "", true),
        (CLEAR, "other", "", false),
        (CLEAR, "owner", "", true),
    ] {
        let authorized = if handler == CLEAR { "owner" } else { "author" };
        let authority = [(
            RECORDS,
            labels
                .intern(Label {
                    confidentiality: vec![vec![Atom::User(authorized.into())]],
                    ..Default::default()
                })
                .unwrap(),
        )]
        .into();
        let policy = BrowserPolicy {
            bindings: [(POLICY, 0)].into(),
            floors: [(
                POLICY,
                vec![IntegrityPattern::AuthoredBy {
                    sender: Some(actor.into()),
                    message_id: None,
                }],
            )]
            .into(),
            ..Default::default()
        };
        let mut world = materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
        world.rows = data.rows.clone();
        let mut fields =
            BTreeMap::from([(KEY.0, Datum::new(Value::Text(text.into()), labels.public()))]);
        if handler == POST {
            fields.insert(
                COUNT.0,
                Datum::new(Value::Principal(actor.into()), labels.public()),
            );
        }
        let mut args = vec![Datum::new(Value::Record(fields), labels.public())];
        if let Some(key) = &target {
            args.push(Datum::new(
                Value::Reference(Reference::Row(key.clone())),
                labels.public(),
            ));
        }
        let viewer = session(&labels, actor, 0);
        if allowed && matches!(handler, EDIT | CLEAR) {
            // An annotation alone can attest creation. Updates must name
            // their writer, and replacing old evidence needs a resolved floor.
            let post_only = authored_plan(&[POST]);
            for (writers, expected) in [
                (None, Cause::Policy),
                (
                    Some(Confidentiality {
                        clauses: Default::default(),
                    }),
                    Cause::Policy,
                ),
                (
                    post_only.policies[&POLICY].authorized_writers.clone(),
                    Cause::Policy,
                ),
                (
                    plan.policies[&POLICY].authorized_writers.clone(),
                    Cause::Integrity,
                ),
            ] {
                let mut variant = plan.clone();
                variant
                    .policies
                    .get_mut(&POLICY)
                    .unwrap()
                    .authorized_writers = writers;
                let mut image = world.clone();
                if expected == Cause::Integrity {
                    if handler == EDIT {
                        continue;
                    }
                    for destination in image.destinations.values_mut() {
                        destination.integrity = None;
                    }
                }
                let variant = verify_plan(&variant).unwrap();
                let (result, cause) = diagnose(|| {
                    let bindings = Default::default();
                    let mut evaluator =
                        Evaluator::new(&variant, &image, &viewer, &identity, &bindings, &authority);
                    evaluator.origin = EventOrigin::Session;
                    evaluator.handler(handler, args.clone(), 1, &mut labels, 65536)
                });
                assert_eq!(result, Err(Refusal::Refused));
                assert_eq!(cause, Some(expected));
            }
        }
        let (result, why) = diagnose(|| {
            let bindings = Default::default();
            let mut evaluator =
                Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
            evaluator.origin = EventOrigin::Session;
            evaluator.handler(handler, args, 1, &mut labels, 65536)
        });
        if !allowed {
            assert_eq!(result, Err(Refusal::Refused));
            assert_eq!(why, Some(Cause::Policy));
            continue;
        }
        let edits = result.unwrap();
        if let Change::Create(key, _) = &edits[0].change {
            target = Some(key.clone());
        }
        apply_rows(&mut world, &edits, &[]);
        let row = &world.rows[target.as_ref().unwrap()];
        assert_eq!(*row.fields[&KEY].value, Value::Text(text.into()));
        assert_eq!(
            *row.fields[&COUNT].value,
            if handler == CLEAR {
                Value::Undefined
            } else {
                Value::Principal("author".into())
            }
        );
        for datum in row.fields.values() {
            assert_eq!(
                labels.resolve(&datum.label).unwrap().integrity(),
                &[IntegrityAtom::AuthoredBy {
                    sender: actor.into(),
                    message_id: None
                }]
            );
        }
        data = world;
    }
}

fn author(name: &str) -> IntegrityAtom {
    IntegrityAtom::AuthoredBy {
        sender: name.into(),
        message_id: None,
    }
}

/// Creates a row as `requester` and then replaces its text. Both events carry
/// text that already has `authors`. Returns the integrity each write stored.
fn create_and_edit(
    plan: &ExecutablePlan,
    origin: EventOrigin,
    authors: &[IntegrityAtom],
) -> Result<[Vec<IntegrityAtom>; 2], Refusal> {
    create_and_edit_with(plan, origin, authors, |_, text, _| text)
}

fn create_and_edit_with(
    plan: &ExecutablePlan,
    origin: EventOrigin,
    authors: &[IntegrityAtom],
    event_field: impl Fn(HandlerId, Datum, &LabelDictionary) -> Datum,
) -> Result<[Vec<IntegrityAtom>; 2], Refusal> {
    let verified = verify_plan(plan).unwrap();
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut labels = LabelDictionary::new();
    let policy = BrowserPolicy {
        bindings: [(POLICY, 0)].into(),
        floors: [(
            POLICY,
            vec![IntegrityPattern::AuthoredBy {
                sender: Some("requester".into()),
                message_id: None,
            }],
        )]
        .into(),
        ..Default::default()
    };
    let mut world = materialize(&policy, plan, [], &mut labels, &Default::default()).unwrap();
    if plan.policies[&POLICY].integrity == IntegrityExpr::None {
        for destination in world.destinations.values_mut() {
            destination.integrity = None;
        }
    }
    let viewer = session(&labels, "requester", 0);
    if !plan.interface.event_floors.is_empty() {
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("requester".into())]],
                ..Default::default()
            })
            .unwrap();
        world.policies.insert(POLICY, private.clone());
        world.existence.insert(RECORDS, private.clone());
        for destination in world.destinations.values_mut() {
            destination.ceiling = private.clone();
        }
        for label in world.field_labels.values_mut() {
            *label = private.clone();
        }
    }
    let label = labels
        .intern(Label {
            integrity: authors.to_vec(),
            ..Default::default()
        })
        .unwrap();
    let trigger = labels.public();
    let mut target: Option<RowKey> = None;
    let mut stored = [vec![], vec![]];
    for (step, handler) in [POST, EDIT].into_iter().enumerate() {
        let text = Datum::new(Value::Text("text".into()), label.clone());
        let mut args = vec![Datum::new(
            Value::Record([(KEY.0, event_field(handler, text, &labels))].into()),
            labels.public(),
        )];
        if let Some(key) = &target {
            args.push(Datum::new(
                Value::Reference(Reference::Row(key.clone())),
                labels.public(),
            ));
        }
        let (bindings, authority) = (Default::default(), Default::default());
        let mut evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        evaluator.origin = origin;
        evaluator.trigger = Some(&trigger);
        let edits = evaluator.handler(handler, args, 1, &mut labels, 65536)?;
        if let Change::Create(key, _) = &edits[0].change {
            target = Some(key.clone());
        }
        apply_rows(&mut world, &edits, &[]);
        let text = &world.rows[target.as_ref().unwrap()].fields[&KEY];
        let stored_label = labels.resolve(&text.label).unwrap();
        if plan.interface.event_floors.contains_key(&handler) {
            assert_eq!(
                stored_label.confidentiality(),
                &[vec![Atom::User("requester".into())]]
            );
        }
        stored[step] = stored_label.integrity().to_vec();
    }
    Ok(stored)
}

/// Declares authorship without requiring it, as `AuthoredByCurrentUser` with
/// one writer does.
fn attested_plan() -> ExecutablePlan {
    let mut plan = authored_plan(&[POST, EDIT]);
    plan.policies.get_mut(&POLICY).unwrap().integrity = IntegrityExpr::None;
    plan
}

#[test]
fn only_a_sessions_own_event_adds_its_principals_authorship() {
    let plan = attested_plan();
    assert_eq!(
        create_and_edit(&plan, EventOrigin::Session, &[]).unwrap(),
        [vec![author("requester")], vec![author("requester")]]
    );
    assert_eq!(
        create_and_edit(&plan, EventOrigin::Engine, &[]).unwrap(),
        [vec![], vec![]]
    );
}

#[test]
fn an_event_no_session_sent_passes_on_the_authorship_of_unchanged_text() {
    let plan = attested_plan();
    for name in ["requester", "other"] {
        let authors = [author(name)];
        assert_eq!(
            create_and_edit(&plan, EventOrigin::Engine, &authors).unwrap(),
            [authors.to_vec(), authors.to_vec()],
            "{name}"
        );
    }
}

#[test]
fn an_event_no_session_sent_cannot_meet_a_required_authorship_it_lacks() {
    let plan = authored_plan(&[POST, EDIT]);
    for authors in [vec![], vec![author("other")]] {
        assert_eq!(
            create_and_edit(&plan, EventOrigin::Engine, &authors),
            Err(Refusal::Refused)
        );
    }
    create_and_edit(&plan, EventOrigin::Engine, &[author("requester")]).unwrap();
}

#[test]
fn an_equal_literal_does_not_copy_event_authorship() {
    let mut plan = attested_plan();
    let edit = plan.handlers[&EDIT].function.0 as usize;
    let string = plan.functions[edit].body.instructions[0].result.unwrap();
    let constant = plan_constant(
        &mut plan,
        string,
        Literal::String {
            value: "text".into(),
        },
    );
    plan.functions[edit].body.instructions[0].operation = Operation::Constant { constant };
    let authors = [author("other")];
    assert_eq!(
        create_and_edit(&plan, EventOrigin::Engine, &authors).unwrap(),
        [authors.to_vec(), vec![]]
    );
}

#[test]
fn confidential_event_fields_retain_the_original_author() {
    let mut plan = attested_plan();
    for handler in [POST, EDIT] {
        plan.interface
            .event_floors
            .insert(handler, [(KEY, POLICY)].into());
    }
    let authors = [author("other")];
    assert_eq!(
        create_and_edit(&plan, EventOrigin::Engine, &authors).unwrap(),
        [authors.to_vec(), authors.to_vec()]
    );
}

#[test]
fn a_branch_or_loop_breaks_the_copy_only_when_it_selects_the_input() {
    for source in [ValueId(0), ValueId(3), ValueId(4)] {
        let mut plan = attested_plan();
        let edit = plan.handlers[&EDIT].function.0 as usize;
        let event = plan.handlers[&EDIT].argument_row_type;
        let boolean = plan_type(&mut plan, TypeDef::Bool);
        let constant = plan_constant(&mut plan, boolean, Literal::Bool { value: true });
        let arm = || {
            Box::new(Arm {
                arguments: vec![ValueId(0)],
                body: Block {
                    parameters: vec![event],
                    result: Some(event),
                    instructions: vec![],
                    exit: Exit::Yield {
                        value: Some(ValueId(0)),
                    },
                },
            })
        };
        let body = &mut plan.functions[edit].body;
        body.instructions.splice(
            0..0,
            [
                instruction(Some(boolean), Operation::Constant { constant }),
                instruction(
                    Some(event),
                    Operation::If {
                        condition: ValueId(2),
                        yes: arm(),
                        no: arm(),
                    },
                ),
                instruction(
                    Some(event),
                    Operation::Loop {
                        initial: vec![ValueId(0)],
                        body: Box::new(arm().body),
                    },
                ),
            ],
        );
        body.instructions[3].operation = Operation::RowGet {
            row: source,
            field: KEY,
        };
        body.instructions[4].operation = Operation::RowSet {
            row: ValueId(1),
            field: KEY,
            value: ValueId(5),
        };
        let authors = [author("other")];
        let stored = create_and_edit(&plan, EventOrigin::Engine, &authors).unwrap();
        assert_eq!(
            stored[1],
            if source == ValueId(0) {
                authors.to_vec()
            } else {
                vec![]
            }
        );
    }
}

#[test]
fn a_nested_record_projection_keeps_the_leaf_author() {
    let mut plan = attested_plan();
    let edit = plan.handlers[&EDIT].function.0 as usize;
    let string = plan.functions[edit].body.instructions[0].result.unwrap();
    let nested = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(KEY.0, field(string))].into(),
        },
    );
    let event = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(nested))].into(),
        },
    );
    plan.handlers.get_mut(&EDIT).unwrap().argument_row_type = event;
    let reference = plan.functions[edit].body.parameters[1];
    let parameters = vec![event, reference];
    plan.functions[edit].signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: parameters.clone(),
            result: UNIT,
        },
    );
    let body = &mut plan.functions[edit].body;
    body.parameters = parameters;
    body.instructions = vec![
        instruction(
            Some(nested),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(
            Some(string),
            Operation::RecordGet {
                record: ValueId(2),
                field: KEY.0,
            },
        ),
        instruction(
            None,
            Operation::RowSet {
                row: ValueId(1),
                field: KEY,
                value: ValueId(3),
            },
        ),
    ];
    let authors = [author("other")];
    let stored = create_and_edit_with(
        &plan,
        EventOrigin::Engine,
        &authors,
        |handler, text, labels| {
            if handler == EDIT {
                Datum::new(Value::Record([(KEY.0, text)].into()), labels.public())
            } else {
                text
            }
        },
    )
    .unwrap();
    assert_eq!(stored[1], authors);
}

#[test]
fn an_unchanged_stored_field_keeps_its_author() {
    let mut plan = attested_plan();
    let edit = plan.handlers[&EDIT].function.0 as usize;
    let function = &mut plan.functions[edit];
    function.body.instructions[0].operation = Operation::RowGet {
        row: ValueId(1),
        field: KEY,
    };
    function
        .effects
        .reads
        .through_parameters
        .insert(ParameterId(1), [KEY].into());
    plan.handlers.get_mut(&EDIT).unwrap().effects = function.effects.clone();
    let InputKind::Reference { reads, .. } = &mut plan.inputs.get_mut(&InputId(0)).unwrap().kind
    else {
        unreachable!()
    };
    reads.insert(KEY);
    let authors = [author("other")];
    let stored = create_and_edit_with(
        &plan,
        EventOrigin::Engine,
        &authors,
        |handler, text, labels| {
            if handler == EDIT {
                Datum::new(Value::Text("ignored".into()), labels.public())
            } else {
                text
            }
        },
    )
    .unwrap();
    assert_eq!(stored[1], authors);
}

#[test]
fn reference_and_runtime_agree_on_session_and_engine_authorship() {
    let mut plan = attested_plan();
    plan.interface
        .event_floors
        .insert(POST, [(KEY, POLICY)].into());
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("requester".into())]],
            ..Default::default()
        })
        .unwrap();
    let write = oracle::WritePolicy {
        ceiling: private.clone(),
        integrity: None,
    };
    let world = oracle::World {
        policies: [(POLICY, private)].into(),
        destinations: [
            (oracle::Destination::Membership(RECORDS), write.clone()),
            (oracle::Destination::Field(RECORDS, KEY), write),
        ]
        .into(),
        context: [(
            ContextValue::Principal,
            oracle::Datum::new(oracle::Value::Principal("requester".into()), public.clone()),
        )]
        .into(),
        ..Default::default()
    };
    for origin in [EventOrigin::Engine, EventOrigin::Session] {
        for integrity in [vec![], vec![author("other")]] {
            let expected = create_and_edit(&plan, origin, &integrity).unwrap();
            let label = labels
                .intern(Label {
                    integrity,
                    ..Default::default()
                })
                .unwrap();
            let text = oracle::Datum::new(oracle::Value::Text("text".into()), label);
            let event = oracle::Datum::new(
                oracle::Value::Record([(KEY.0, text)].into()),
                public.clone(),
            );
            let viewer = session(&labels, "requester", 0);
            let run = oracle::interpret_handler(
                &plan,
                POST,
                vec![event],
                &Environment {
                    origin,
                    world: &world,
                    clearance: viewer.clearance(),
                    reader: None,
                    library: &BTreeMap::new(),
                    identity: &SpaceIdentity::new(&[1; 32]),
                    ingress: 1,
                },
                &mut labels,
                65536,
            )
            .unwrap();
            run.result.unwrap();
            let oracle::Change::Create(_, row) = &run.changes[0].change else {
                panic!("expected a row creation");
            };
            assert_eq!(
                labels
                    .resolve(&row.fields[&KEY].label)
                    .unwrap()
                    .confidentiality(),
                &[vec![Atom::User("requester".into())]]
            );
            assert_eq!(
                labels.resolve(&row.fields[&KEY].label).unwrap().integrity(),
                expected[0]
            );
        }
    }
}
