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
            Value::Record([(KEY.0, text)].into()),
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
        stored[step] = labels.resolve(&text.label).unwrap().integrity().to_vec();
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
