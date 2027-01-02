//! Exercises creation, replacement and erasure with per-write evidence.

use super::*;
use commonfabric_core_exec::{
    Reference,
    cfc::{Cause, diagnose},
    eval::EventOrigin,
    runtime::{Change, apply_rows},
};
use commonfabric_core_kernel::{ExternalIngest, IntegrityAtom, IntegrityPattern};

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
            // An explicit writer and an integrity floor each still apply.
            let post_only = authored_plan(&[POST]);
            for (writers, expected) in [
                (post_only.policies[&POLICY].authorized_writers.clone(), None),
                (
                    plan.policies[&POLICY].authorized_writers.clone(),
                    Some(Cause::Integrity),
                ),
            ] {
                let mut variant = plan.clone();
                variant
                    .policies
                    .get_mut(&POLICY)
                    .unwrap()
                    .authorized_writers = writers;
                let mut image = world.clone();
                if expected == Some(Cause::Integrity) {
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
                #[cfg(target_arch = "wasm32")]
                assert_eq!(result, Err(Refusal::Unavailable));
                #[cfg(not(target_arch = "wasm32"))]
                if expected.is_none() {
                    assert!(
                        matches!(result, Err(Refusal::Observed(reason)) if reason.class() == commonfabric_core_store::schema::outcome::ReasonClass::Label)
                    );
                } else {
                    assert_eq!(result, Err(Refusal::Unavailable));
                }
                assert_eq!(cause, expected);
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
            assert!(matches!(result, Err(Refusal::Denied(_))));
            assert_eq!(why, None);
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

#[test]
fn each_edit_names_its_writer_unless_the_task_restricts_who_can_edit() {
    for restricted in [false, true] {
        let mut plan = attested_plan();
        let policy = plan.policies.get_mut(&POLICY).unwrap();
        policy.authorized_writers = None;
        if restricted {
            let ceiling = PolicyId(1);
            let mut writers = policy.clone();
            writers.authorship = None;
            writers.authorized_writers = Some(Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [PolicyAtom {
                        kind: atom_kind::OWNER_PRINCIPAL,
                        parameters: vec![AtomParameter::Principal {
                            value: "Ada".into(),
                        }],
                        guards: Default::default(),
                        evidence: Default::default(),
                    }]
                    .into(),
                }]
                .into(),
            });
            plan.policies.insert(ceiling, writers);
            let fields = &mut plan.relations.get_mut(&RECORDS).unwrap().fields;
            fields.get_mut(&KEY).unwrap().write_ceiling = Some(ceiling);
        }
        let verified = verify_plan(&plan).unwrap();
        let identity = SpaceIdentity::new(&[1; 32]);
        let mut labels = LabelDictionary::new();
        let policy = BrowserPolicy {
            bindings: plan.policies.keys().map(|id| (*id, 0)).collect(),
            ..Default::default()
        };
        let mut world = materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
        let mut target: Option<RowKey> = None;
        let authority = BTreeMap::new();
        for (handler, actor, task) in [
            (POST, "Ada", "Buy mil"),
            (EDIT, "Ada", "Buy milk"),
            (EDIT, "Ben", "Buy oat milk"),
        ] {
            let text = Datum::new(Value::Text(task.into()), labels.public());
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
            let mut viewer = session(&labels, actor, 0);
            viewer.bind_owner("Ada".into());
            let bindings = Default::default();
            let mut evaluator =
                Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
            evaluator.origin = EventOrigin::Session;
            let result = evaluator.handler(handler, args, 1, &mut labels, 65536);
            if restricted && actor == "Ben" {
                assert_eq!(result, Err(Refusal::Evidence));
                continue;
            }
            let edits = result.unwrap();
            if let Change::Create(key, _) = &edits[0].change {
                target = Some(key.clone());
            }
            apply_rows(&mut world, &edits, &[]);
            let saved = &world.rows[target.as_ref().unwrap()].fields[&KEY];
            assert_eq!(*saved.value, Value::Text(task.into()));
            assert_eq!(
                labels.resolve(&saved.label).unwrap().integrity(),
                [author(actor)]
            );
        }
    }
}

pub(super) fn author(name: &str) -> IntegrityAtom {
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
    create_and_edit_with(plan, (origin, None), authors, |_, text, _| text)
}

fn create_and_edit_with(
    plan: &ExecutablePlan,
    (origin, delegate): (EventOrigin, Option<&str>),
    authors: &[IntegrityAtom],
    event_field: impl Fn(HandlerId, Datum, &LabelDictionary) -> Datum,
) -> Result<[Vec<IntegrityAtom>; 2], Refusal> {
    create_and_edit_in(plan, (origin, delegate), authors, event_field).map(|(stored, ..)| stored)
}

/// Also returns the rows that the two writes left, and what their labels mean.
fn create_and_edit_in(
    plan: &ExecutablePlan,
    (origin, delegate): (EventOrigin, Option<&str>),
    authors: &[IntegrityAtom],
    event_field: impl Fn(HandlerId, Datum, &LabelDictionary) -> Datum,
) -> Result<([Vec<IntegrityAtom>; 2], World, LabelDictionary), Refusal> {
    let verified = verify_plan(plan).unwrap();
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut labels = LabelDictionary::new();
    let floor = |policy: &PolicyDef| match &policy.integrity {
        IntegrityExpr::Atom { atom } if atom.kind == atom_kind::AUTHORED_FOR => {
            IntegrityPattern::AuthoredFor {
                principal: "requester".into(),
            }
        }
        IntegrityExpr::Atom { atom } if atom.kind == atom_kind::REPRESENTS_PRINCIPAL => {
            IntegrityPattern::RepresentsPrincipal {
                subject: "requester".into(),
            }
        }
        _ => IntegrityPattern::AuthoredBy {
            sender: Some("requester".into()),
            message_id: None,
        },
    };
    let policy = BrowserPolicy {
        bindings: plan.policies.keys().map(|id| (*id, 0)).collect(),
        floors: plan
            .policies
            .iter()
            .map(|(id, policy)| (*id, vec![floor(policy)]))
            .collect(),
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
        evaluator.delegate = delegate;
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
    Ok((stored, world, labels))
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

/// A verb can require integrity of the event itself, whoever sends it.
#[test]
fn a_verb_refuses_an_event_without_the_integrity_of_its_caller() {
    let mut plan = attested_plan();
    let mut required = plan.policies[&POLICY].clone();
    required.integrity = authored_plan(&[POST, EDIT]).policies[&POLICY]
        .integrity
        .clone();
    let caller = PolicyId(90);
    plan.policies.insert(caller, required);
    let post = plan.handlers.get_mut(&POST).unwrap();
    post.exported_verb = Some(RECEIVE);
    let mut verb = plan.interface.verbs[&VerbId(0)].clone();
    verb.name = receive_contract(post.argument_row_type).verbs[&RECEIVE]
        .name
        .clone();
    verb.argument_row_type = post.argument_row_type;
    verb.handler = POST;
    verb.effects = post.effects.clone();
    plan.interface.verbs.insert(RECEIVE, verb);
    assert!(create_and_edit(&plan, EventOrigin::Session, &[]).is_ok());
    let verb = plan.interface.verbs.get_mut(&RECEIVE).unwrap();
    verb.caller_requirements = Some(caller);
    let refused = create_and_edit(&plan, EventOrigin::Session, &[]);
    assert!(matches!(refused, Err(Refusal::Evidence)), "{refused:?}");
}

fn written_for(principal: &str) -> IntegrityAtom {
    IntegrityAtom::AuthoredFor {
        principal: principal.into(),
        delegate: "agent".into(),
    }
}

/// Changes both the claim a field declares and the one it requires.
fn accept_delegates(plan: &mut ExecutablePlan) {
    let policy = plan.policies.get_mut(&POLICY).unwrap();
    policy.authorship.as_mut().unwrap().kind = atom_kind::AUTHORED_FOR;
    if let IntegrityExpr::Atom { atom } = &mut policy.integrity {
        atom.kind = atom_kind::AUTHORED_FOR;
    }
}

#[test]
fn a_delegates_event_never_adds_its_principals_authorship() {
    for accept in [false, true] {
        let mut plan = attested_plan();
        if accept {
            accept_delegates(&mut plan);
        }
        let store = |delegate, authors: &[IntegrityAtom]| {
            let origin = (EventOrigin::Delegate, delegate);
            create_and_edit_with(&plan, origin, authors, |_, text, _| text).unwrap()
        };
        assert_eq!(store(None, &[]), [vec![], vec![]]);
        // A delegate that sends the person's own words is still the writer.
        let original = author("other");
        assert_eq!(
            store(Some("agent"), std::slice::from_ref(&original)),
            [vec![original.clone()], vec![original]]
        );
        for authors in [vec![], vec![author("requester")]] {
            assert_eq!(
                store(Some("agent"), &authors),
                [
                    vec![written_for("requester")],
                    vec![written_for("requester")]
                ]
            );
        }
    }
}

#[test]
fn a_copy_of_another_persons_text_never_names_the_person_who_copied_it() {
    for claim in [author("ada"), written_for("ada")] {
        let text = std::slice::from_ref(&claim);
        assert_eq!(
            create_and_edit(&attested_plan(), EventOrigin::Session, text).unwrap(),
            [text.to_vec(), text.to_vec()]
        );
        assert_eq!(
            create_and_edit(&authored_plan(&[POST, EDIT]), EventOrigin::Session, text),
            Err(Refusal::Evidence)
        );
    }
}

#[test]
fn a_field_that_accepts_a_delegate_also_accepts_its_principal() {
    let direct = authored_plan(&[POST, EDIT]);
    let mut either = direct.clone();
    accept_delegates(&mut either);
    let write = |plan, origin, authors: &[IntegrityAtom]| {
        create_and_edit_with(plan, origin, authors, |_, text, _| text)
    };
    let session = (EventOrigin::Session, None);
    let delegate = (EventOrigin::Delegate, Some("agent"));
    for plan in [&direct, &either] {
        assert_eq!(
            write(plan, session, &[]).unwrap(),
            [vec![author("requester")], vec![author("requester")]]
        );
    }
    assert_eq!(
        write(&either, delegate, &[]).unwrap(),
        [
            vec![written_for("requester")],
            vec![written_for("requester")]
        ]
    );
    // Without the recorded claim, the delegate's write cannot show who made it.
    assert_eq!(
        write(&either, (EventOrigin::Delegate, None), &[]),
        Err(Refusal::Evidence)
    );
    assert_eq!(write(&direct, delegate, &[]), Err(Refusal::Evidence));
    // A rule passes on either claim and adds none.
    let rule = (EventOrigin::Engine, None);
    let written = [written_for("requester")];
    assert_eq!(
        write(&either, rule, &written).unwrap(),
        [written.to_vec(), written.to_vec()]
    );
    assert_eq!(write(&direct, rule, &written), Err(Refusal::Evidence));
    assert_eq!(write(&either, rule, &[]), Err(Refusal::Evidence));
}

#[test]
fn a_pattern_reads_whom_a_text_was_written_for_and_can_require_it() {
    const CLAIM: PolicyId = PolicyId(1);
    let (by, for_them) = (author("requester"), written_for("requester"));
    for (kind, evidence, found) in [
        (atom_kind::AUTHORED_BY, &by, true),
        (atom_kind::AUTHORED_BY, &for_them, false),
        (atom_kind::AUTHORED_FOR, &by, true),
        (atom_kind::AUTHORED_FOR, &for_them, true),
        (atom_kind::REPRESENTS_PRINCIPAL, &by, false),
        (atom_kind::REPRESENTS_PRINCIPAL, &for_them, false),
    ] {
        for require in [false, true] {
            let mut plan = attested_plan();
            let mut policy = plan.policies[&POLICY].clone();
            let mut atom = policy.authorship.take().unwrap();
            atom.kind = kind;
            policy.authorized_writers = None;
            policy.integrity = IntegrityExpr::Atom { atom };
            plan.policies.insert(CLAIM, policy);
            let principal = plan_type(&mut plan, TypeDef::Principal);
            let optional = plan_type(&mut plan, TypeDef::Optional { value: principal });
            let boolean = plan_type(&mut plan, TypeDef::Bool);
            let edit = plan.handlers[&EDIT].function.0 as usize;
            let body = &mut plan.functions[edit].body.instructions;
            let string = body[0].result.unwrap();
            let text = ValueId(2);
            body.truncate(1);
            body.extend([
                instruction(
                    Some(optional),
                    Operation::PrincipalOf {
                        kind,
                        values: vec![text],
                    },
                ),
                instruction(
                    Some(boolean),
                    Operation::LabelMeets {
                        value: text,
                        requirement: CLAIM,
                    },
                ),
            ]);
            if require {
                body.push(instruction(
                    Some(string),
                    Operation::RequireIntegrity {
                        value: text,
                        meets: ValueId(4),
                    },
                ));
            }
            body.extend(
                [
                    (KEY, if require { ValueId(5) } else { text }),
                    (COUNT, ValueId(3)),
                ]
                .map(|(field, value)| {
                    instruction(
                        None,
                        Operation::RowSet {
                            row: ValueId(1),
                            field,
                            value,
                        },
                    )
                }),
            );
            let effects = &mut plan.functions[edit].effects;
            effects
                .writes_through_parameters
                .insert(ParameterId(1), [KEY, COUNT].into());
            plan.handlers.get_mut(&EDIT).unwrap().effects = effects.clone();

            let result = create_and_edit_in(
                &plan,
                (EventOrigin::Engine, None),
                std::slice::from_ref(evidence),
                |_, text, _| text,
            );
            if require && !found {
                assert_eq!(result.err(), Some(Refusal::Evidence), "{kind} {evidence:?}");
                continue;
            }
            let (_, world, labels) = result.unwrap();
            let row = world.rows.values().next().unwrap();
            let principal = match &*row.fields[&COUNT].value {
                Value::Some(principal) => Some(principal),
                Value::Undefined => None,
                value => panic!("expected an optional principal, not {value:?}"),
            };
            let name = principal.map(|principal| (*principal.value).clone());
            let expected = found.then(|| Value::Principal("requester".into()));
            assert_eq!(name, expected, "{kind} {evidence:?}");
            // The author wrote the text, not the name that was read from it.
            if let Some(principal) = principal {
                assert_eq!(labels.resolve(&principal.label).unwrap().integrity(), []);
            }
        }
    }
}

/// The integrity a new row stores for its text and for the principal field,
/// which declares `RepresentsCurrentUser`. Another person wrote the text.
fn create_represented_row(
    origin: EventOrigin,
    who: Option<&str>,
) -> Result<[Vec<IntegrityAtom>; 2], Refusal> {
    let mut plan = attested_plan();
    let represents = PolicyId(1);
    let mut policy = plan.policies[&POLICY].clone();
    let mut claim = policy.authorship.take().unwrap();
    claim.kind = atom_kind::REPRESENTS_PRINCIPAL;
    policy.represented_principal = Some(claim);
    plan.policies.insert(represents, policy);
    let column = plan
        .relations
        .get_mut(&RECORDS)
        .unwrap()
        .fields
        .get_mut(&COUNT)
        .unwrap();
    column.floor = Some(represents);
    column.write_ceiling = Some(represents);

    let verified = verify_plan(&plan).unwrap();
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut labels = LabelDictionary::new();
    let policy = BrowserPolicy {
        bindings: [(POLICY, 0), (represents, 0)].into(),
        ..Default::default()
    };
    let world = materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
    let viewer = session(&labels, "requester", 0);
    let written = labels
        .intern(Label {
            integrity: vec![author("other")],
            ..Default::default()
        })
        .unwrap();
    let mut fields = BTreeMap::from([(KEY.0, Datum::new(Value::Text("text".into()), written))]);
    if let Some(who) = who {
        let person = Datum::new(Value::Principal(who.into()), labels.public());
        fields.insert(COUNT.0, Datum::new(Value::Some(person), labels.public()));
    }
    let event = Value::Record(fields);
    let trigger = labels.public();
    let (bindings, authority) = (Default::default(), Default::default());
    let mut evaluator =
        Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    evaluator.origin = origin;
    evaluator.trigger = Some(&trigger);
    let event = Datum::new(event, labels.public());
    let edits = evaluator.handler(POST, vec![event], 1, &mut labels, 65536)?;
    let Change::Create(_, row) = &edits[0].change else {
        panic!("expected a new row")
    };
    assert_eq!(row.fields.contains_key(&COUNT), who.is_some());
    Ok([KEY, COUNT].map(|field| {
        let Some(value) = row.fields.get(&field) else {
            return vec![];
        };
        labels.resolve(&value.label).unwrap().integrity().to_vec()
    }))
}

#[test]
fn only_a_sessions_event_attests_that_a_row_represents_its_principal() {
    let represents = IntegrityAtom::RepresentsPrincipal {
        subject: "requester".into(),
    };
    // A delegate acts for the principal, so its rows represent them too.
    for origin in [EventOrigin::Session, EventOrigin::Delegate] {
        let [_, principal] = create_represented_row(origin, Some("requester")).unwrap();
        assert_eq!(principal, std::slice::from_ref(&represents), "{origin:?}");
        let [_, absent] = create_represented_row(origin, None).unwrap();
        assert!(absent.is_empty());
        assert_eq!(
            create_represented_row(origin, Some("other")),
            Err(Refusal::Evidence)
        );
    }

    let [text, principal] = create_represented_row(EventOrigin::Engine, Some("requester")).unwrap();
    assert_eq!(text, [author("other")]);
    assert_eq!(principal, []);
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
            Err(Refusal::Evidence)
        );
    }
    create_and_edit(&plan, EventOrigin::Engine, &[author("requester")]).unwrap();
}

fn edit_with_equal_literal(plan: &mut ExecutablePlan) {
    let edit = plan.handlers[&EDIT].function.0 as usize;
    let string = plan.functions[edit].body.instructions[0].result.unwrap();
    let constant = plan_constant(
        plan,
        string,
        Literal::String {
            value: "text".into(),
        },
    );
    plan.functions[edit].body.instructions[0].operation = Operation::Constant { constant };
}

#[test]
fn an_equal_literal_does_not_copy_event_authorship() {
    let mut plan = attested_plan();
    edit_with_equal_literal(&mut plan);
    let authors = [author("other")];
    assert_eq!(
        create_and_edit(&plan, EventOrigin::Engine, &authors).unwrap(),
        [authors.to_vec(), vec![]]
    );
}

/// LABEL-120. The operation decides, so the text here has no white space.
#[test]
fn only_a_trimmed_text_keeps_its_writers_when_code_computes_it() {
    use commonfabric_core_verify::BootstrapLibraryOp as Op;
    let mut writers = vec![author("other"), written_for("third")];
    writers.sort();
    // The digest of a receipt no longer fits a computed text.
    let receipt = IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
        channel: "mail".into(),
        audience: "requester".into(),
        received_at: "1".into(),
        value_digest: "abc".into(),
    });
    for (op, kept) in [
        (Op::StringTrim, true),
        (Op::StringTrimStart, true),
        (Op::StringTrimEnd, true),
        (Op::StringLowerCase, false),
    ] {
        let mut plan = attested_plan();
        let edit = plan.handlers[&EDIT].function.0 as usize;
        let body = &mut plan.functions[edit].body;
        let string = body.instructions[0].result;
        body.instructions.insert(
            1,
            instruction(
                string,
                Operation::Library {
                    op: LibraryOpId(op as u32),
                    arguments: vec![ValueId(2)],
                    regex: None,
                },
            ),
        );
        body.instructions[2].operation = Operation::RowSet {
            row: ValueId(1),
            field: KEY,
            value: ValueId(3),
        };
        let text = [writers.as_slice(), std::slice::from_ref(&receipt)].concat();
        let [_, stored] = create_and_edit(&plan, EventOrigin::Engine, &text).unwrap();
        let expected = if kept { writers.clone() } else { vec![] };
        assert_eq!(stored, expected, "{}", op as u32);
    }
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
fn a_branch_or_a_loop_passes_on_the_author_of_the_input() {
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
        assert_eq!(stored[1], authors);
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
        (EventOrigin::Engine, None),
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
        (EventOrigin::Engine, None),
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

#[derive(Clone, Copy)]
enum Source {
    PlainScalar,
    GuardedPositions(u32),
    Record,
    SelectedRecord,
    IndexedRecord,
    LoopResult,
    SelectedRow,
    SelectedDestination,
    ConditionalWrite,
    AfterReturnGuard,
    AfterFallthrough,
    Forward(Projection),
    MixedOverwrite,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Projection {
    Direct,
    GuardedDirect,
    GuardedCheck,
    GuardedSend,
    ArrayGet,
    GuardedField,
    LoopRecord,
    SelectedRow,
    SelectedRecord,
    SelectedField,
    SelectedFieldDestination,
}

impl Source {
    fn field_references(self) -> bool {
        matches!(
            self,
            Self::Forward(
                Projection::SelectedField
                    | Projection::SelectedFieldDestination
                    | Projection::GuardedField
            )
        )
    }
}

const INTERFACE: InterfaceId = InterfaceId(1);
const RECEIVE: VerbId = VerbId(1);
const ALICE: PolicyId = PolicyId(1);

fn message_type(plan: &mut ExecutablePlan) -> TypeId {
    let string = plan_type(plan, TypeDef::String);
    let boolean = plan_type(plan, TypeDef::Bool);
    plan_type(
        plan,
        TypeDef::Row {
            fields: [(KEY, field(string)), (COUNT, field(boolean))].into(),
        },
    )
}

fn receive_contract(message: TypeId) -> MinimumInterface {
    MinimumInterface {
        inputs: Default::default(),
        outputs: Default::default(),
        queries: Default::default(),
        verbs: [(
            RECEIVE,
            ContractVerb {
                name: ExportName {
                    current: "receive".into(),
                    former: Default::default(),
                },
                argument_row_type: message,
                result: UNIT,
                caller_requirements: None,
            },
        )]
        .into(),
        allow_skip: false,
    }
}

fn receiver_plan() -> ExecutablePlan {
    let mut plan = attested_plan();
    let message = message_type(&mut plan);
    let edit = plan.handlers[&EDIT].function.0 as usize;
    let parameters = vec![message, plan.functions[edit].body.parameters[1]];
    plan.functions[edit].signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: parameters.clone(),
            result: UNIT,
        },
    );
    plan.functions[edit].body.parameters = parameters;
    let handler = plan.handlers.get_mut(&EDIT).unwrap();
    handler.argument_row_type = message;
    handler.exported_verb = Some(RECEIVE);
    let contract = receive_contract(message);
    let mut verb = plan.interface.verbs[&VerbId(0)].clone();
    verb.name = contract.verbs[&RECEIVE].name.clone();
    verb.argument_row_type = message;
    verb.handler = EDIT;
    verb.effects = handler.effects.clone();
    plan.interface.verbs.insert(RECEIVE, verb);
    plan.interface.provides.insert(INTERFACE, contract);
    plan
}

const CONCAT: LibraryOpId =
    LibraryOpId(commonfabric_core_verify::BootstrapLibraryOp::StringConcat as u32);

fn plain_text_destination(plan: &mut ExecutablePlan) {
    let fields = &mut plan.relations.get_mut(&RECORDS).unwrap().fields;
    let text = fields.get_mut(&KEY).unwrap();
    text.floor = None;
    text.write_ceiling = None;
}

const TMP: FieldId = FieldId(2);
const FLAG: FieldId = FieldId(0);
const A: FieldId = FieldId(1);
const B: FieldId = FieldId(2);
const INDEX: FieldId = FieldId(3);

fn intermediate_plan(source: Source) -> ExecutablePlan {
    let mut plan = attested_plan();
    let edit = plan.handlers[&EDIT].function.0 as usize;
    let string = plan_type(&mut plan, TypeDef::String);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let nested = if matches!(source, Source::GuardedPositions(_)) {
        let number = plan_type(&mut plan, TypeDef::Number);
        record_type(&mut plan, &[number])
    } else {
        record_type(&mut plan, &[string])
    };
    let event = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [
                (FLAG, field(boolean)),
                (A, field(nested)),
                (B, field(nested)),
                (INDEX, field(INT)),
            ]
            .into(),
        },
    );
    let row = plan.relations[&RECORDS].row_type;
    let TypeDef::Row { fields } = &mut plan.types[row.0 as usize] else {
        unreachable!()
    };
    fields.insert(TMP, field(nested));
    let mut tmp = plan.relations[&RECORDS].fields[&KEY].clone();
    tmp.ty = field(nested);
    tmp.floor = None;
    tmp.write_ceiling = None;
    plan.relations
        .get_mut(&RECORDS)
        .unwrap()
        .fields
        .insert(TMP, tmp);
    let reference = if source.field_references() {
        plan_type(
            &mut plan,
            TypeDef::Reference {
                kind: RefKind::Writable {
                    row_type: row,
                    field: TMP,
                },
            },
        )
    } else {
        plan.functions[edit].body.parameters[1]
    };
    let mut parameters = vec![event, reference, reference];
    if matches!(source, Source::Forward(_)) {
        let member = plan_type(
            &mut plan,
            TypeDef::Reference {
                kind: RefKind::Instance {
                    interface: INTERFACE,
                },
            },
        );
        parameters.push(member);
        plan.inputs.insert(
            InputId(2),
            InputDef {
                ty: member,
                kind: InputKind::Reference {
                    reads: Default::default(),
                    writes: Default::default(),
                },
                ..plan.inputs[&InputId(0)].clone()
            },
        );
        plan.handlers
            .get_mut(&EDIT)
            .unwrap()
            .state
            .insert(ParameterId(3), InputId(2));
        let mut policy = plan.policies[&POLICY].clone();
        let mut atom = policy.authorship.take().unwrap();
        atom.parameters = vec![AtomParameter::Principal {
            value: "alice".into(),
        }];
        policy.integrity = IntegrityExpr::Atom { atom };
        policy.authorized_writers = None;
        plan.policies.insert(ALICE, policy);
        plan.functions[edit]
            .effects
            .sends
            .insert(EventTarget::Member {
                interface: INTERFACE,
                verb: RECEIVE,
            });
    }
    let signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: parameters.clone(),
            result: UNIT,
        },
    );
    let get = |ty, row, field| {
        instruction(
            Some(ty),
            Operation::RowGet {
                row: ValueId(row),
                field,
            },
        )
    };
    let set = |row, field, value| {
        instruction(
            None,
            Operation::RowSet {
                row: ValueId(row),
                field,
                value: ValueId(value),
            },
        )
    };
    let select = |ty, left, right| {
        let arm = |id| {
            Box::new(Arm {
                arguments: vec![ValueId(id)],
                body: Block {
                    parameters: vec![ty],
                    result: Some(ty),
                    instructions: vec![],
                    exit: Exit::Yield {
                        value: Some(ValueId(0)),
                    },
                },
            })
        };
        instruction(
            Some(ty),
            Operation::If {
                condition: ValueId(parameters.len() as u32),
                yes: arm(left),
                no: arm(right),
            },
        )
    };
    let text = |record| {
        instruction(
            Some(string),
            Operation::RecordGet {
                record: ValueId(record),
                field: KEY.0,
            },
        )
    };
    let loop_result = |ty, input| {
        instruction(
            Some(ty),
            Operation::Loop {
                initial: vec![ValueId(input)],
                body: Box::new(Block {
                    parameters: vec![ty],
                    result: Some(ty),
                    instructions: vec![],
                    exit: Exit::Yield {
                        value: Some(ValueId(0)),
                    },
                }),
            },
        )
    };
    let branch = |instructions, otherwise| {
        let arm = |instructions, exit| {
            Box::new(Arm {
                arguments: vec![ValueId(1), ValueId(0)],
                body: Block {
                    parameters: vec![reference, event],
                    result: None,
                    instructions,
                    exit,
                },
            })
        };
        instruction(
            None,
            Operation::If {
                condition: ValueId(parameters.len() as u32),
                yes: arm(instructions, Exit::Yield { value: None }),
                no: arm(vec![], otherwise),
            },
        )
    };
    let mut instructions = match source {
        Source::PlainScalar => {
            plain_text_destination(&mut plan);
            vec![
                get(nested, 0, B),
                text(3),
                set(1, KEY, 4),
                get(string, 1, KEY),
                set(1, KEY, 5),
                instruction(
                    Some(string),
                    Operation::Library {
                        op: CONCAT,
                        arguments: vec![ValueId(5), ValueId(5)],
                        regex: None,
                    },
                ),
                set(1, KEY, 6),
            ]
        }
        Source::GuardedPositions(count) => {
            // Every selection rebuilds the same original while earlier copies remain live.
            let mut body = vec![
                get(boolean, 0, FLAG),
                get(nested, 2, TMP),
                get(nested, 0, A),
                branch(vec![], Exit::Return { value: None }),
            ];
            for i in 0..count {
                body.push(select(nested, 4, 5));
                body.push(set(1, TMP, 6 + i));
            }
            body.push(set(1, TMP, 5));
            body
        }
        Source::SelectedDestination => vec![
            get(boolean, 0, FLAG),
            get(nested, 0, A),
            get(nested, 0, B),
            select(reference, 1, 2),
            set(6, TMP, 4),
            select(reference, 2, 1),
            set(7, TMP, 5),
            get(nested, 1, TMP),
            text(8),
            set(1, KEY, 9),
        ],
        Source::ConditionalWrite => vec![
            get(boolean, 0, FLAG),
            branch(
                vec![get(nested, 1, A), set(0, TMP, 2)],
                Exit::Yield { value: None },
            ),
            get(nested, 1, TMP),
            text(4),
            set(1, KEY, 5),
        ],
        Source::AfterFallthrough => vec![
            get(boolean, 0, FLAG),
            branch(
                vec![get(nested, 1, B), set(0, TMP, 2)],
                Exit::Yield { value: None },
            ),
            get(nested, 0, A),
            text(4),
            set(1, KEY, 5),
        ],
        Source::AfterReturnGuard => vec![
            get(boolean, 0, FLAG),
            branch(vec![], Exit::Return { value: None }),
            get(nested, 0, A),
            set(1, TMP, 4),
            get(nested, 1, TMP),
            text(5),
            set(1, KEY, 6),
        ],
        Source::Forward(projection) => {
            let message = message_type(&mut plan);
            plan.interface
                .requires
                .insert(INTERFACE, receive_contract(message));
            let first = match projection {
                Projection::ArrayGet => get(INT, 0, INDEX),
                _ => get(boolean, 0, FLAG),
            };
            let guard = || branch(vec![], Exit::Return { value: None });
            let mut body = vec![first];
            if projection == Projection::GuardedDirect {
                body.push(guard());
            }
            body.push(get(nested, 0, A));
            let record = match projection {
                Projection::GuardedDirect | Projection::GuardedCheck | Projection::GuardedSend => 5,
                _ => {
                    body.push(get(nested, 0, B));
                    8
                }
            };
            match projection {
                Projection::GuardedDirect | Projection::GuardedCheck | Projection::GuardedSend => {}
                Projection::ArrayGet => {
                    let array = plan_type(&mut plan, TypeDef::Array { element: nested });
                    body.extend([
                        instruction(
                            Some(array),
                            Operation::ArrayNew {
                                elements: vec![ValueId(5), ValueId(6)],
                            },
                        ),
                        instruction(
                            Some(nested),
                            Operation::ArrayGet {
                                array: ValueId(7),
                                index: ValueId(4),
                                out_of_range: OutOfRange::Fault,
                            },
                        ),
                    ]);
                }
                Projection::GuardedField => body.extend([
                    instruction(
                        None,
                        Operation::Loop {
                            initial: vec![
                                ValueId(0),
                                ValueId(1),
                                ValueId(2),
                                ValueId(3),
                                ValueId(4),
                            ],
                            body: Box::new(Block {
                                parameters: parameters.iter().copied().chain([boolean]).collect(),
                                result: None,
                                instructions: vec![branch(vec![], Exit::Return { value: None })],
                                exit: Exit::Yield { value: None },
                            }),
                        },
                    ),
                    instruction(
                        None,
                        Operation::FieldSet {
                            reference: ValueId(1),
                            value: ValueId(5),
                        },
                    ),
                    instruction(
                        Some(nested),
                        Operation::FieldGet {
                            reference: ValueId(1),
                        },
                    ),
                    instruction(Some(nested), Operation::Copy { value: ValueId(7) }),
                ]),
                Projection::LoopRecord => {
                    body.extend([set(1, TMP, 5), get(nested, 1, TMP), loop_result(nested, 7)])
                }
                Projection::SelectedRecord => body.extend([
                    select(nested, 5, 6),
                    instruction(Some(nested), Operation::Copy { value: ValueId(7) }),
                ]),
                Projection::SelectedField | Projection::SelectedFieldDestination => {
                    let (destination, source) = if projection == Projection::SelectedField {
                        (1, 7)
                    } else {
                        (7, 1)
                    };
                    body.extend([
                        select(reference, 1, 2),
                        instruction(
                            None,
                            Operation::FieldSet {
                                reference: ValueId(destination),
                                value: ValueId(5),
                            },
                        ),
                        instruction(
                            None,
                            Operation::FieldSet {
                                reference: ValueId(2),
                                value: ValueId(6),
                            },
                        ),
                        instruction(
                            Some(nested),
                            Operation::FieldGet {
                                reference: ValueId(source),
                            },
                        ),
                    ]);
                }
                Projection::Direct | Projection::SelectedRow => body.extend([
                    set(1, TMP, 5),
                    set(2, TMP, 6),
                    select(reference, 1, 2),
                    get(
                        nested,
                        if projection == Projection::SelectedRow {
                            7
                        } else {
                            1
                        },
                        TMP,
                    ),
                ]),
            }
            body.push(text(record));
            if projection == Projection::GuardedCheck {
                body.push(guard());
            }
            body.extend([
                instruction(
                    Some(boolean),
                    Operation::LabelMeets {
                        value: ValueId(record + 1),
                        requirement: ALICE,
                    },
                ),
                instruction(
                    Some(message),
                    Operation::RecordNew {
                        fields: vec![
                            RecordEntry {
                                field: KEY.0,
                                value: ValueId(record + 1),
                            },
                            RecordEntry {
                                field: COUNT.0,
                                value: ValueId(record + 2),
                            },
                        ],
                    },
                ),
            ]);
            if projection == Projection::GuardedSend {
                body.push(guard());
            }
            body.push(instruction(
                None,
                Operation::SendMember {
                    member: ValueId(3),
                    interface: INTERFACE,
                    verb: RECEIVE,
                    event: ValueId(record + 3),
                },
            ));
            body
        }
        Source::MixedOverwrite => {
            let column = plan
                .relations
                .get_mut(&RECORDS)
                .unwrap()
                .fields
                .get_mut(&KEY)
                .unwrap();
            column.floor = None;
            column.write_ceiling = None;
            let constant = plan_constant(
                &mut plan,
                string,
                Literal::String {
                    value: "replacement".into(),
                },
            );
            vec![
                instruction(Some(string), Operation::Constant { constant }),
                set(1, KEY, 3),
            ]
        }
        Source::SelectedRow => vec![
            get(boolean, 0, FLAG),
            select(reference, 1, 2),
            get(string, 4, KEY),
            set(1, KEY, 5),
        ],
        Source::Record => vec![get(nested, 0, A)],
        Source::SelectedRecord => vec![
            get(boolean, 0, FLAG),
            get(nested, 0, A),
            get(nested, 0, B),
            select(nested, 4, 5),
        ],
        Source::IndexedRecord => {
            let array = plan_type(&mut plan, TypeDef::Array { element: nested });
            vec![
                get(nested, 0, B),
                get(INT, 0, INDEX),
                instruction(
                    Some(array),
                    Operation::ArrayNew {
                        elements: vec![ValueId(3)],
                    },
                ),
                instruction(
                    Some(nested),
                    Operation::ArrayGet {
                        array: ValueId(5),
                        index: ValueId(4),
                        out_of_range: OutOfRange::Fault,
                    },
                ),
            ]
        }
        Source::LoopResult => vec![get(nested, 0, B), loop_result(nested, 3)],
    };
    if matches!(
        source,
        Source::Record | Source::SelectedRecord | Source::IndexedRecord | Source::LoopResult
    ) {
        let record = (parameters.len() + instructions.len() - 1) as u32;
        instructions.extend([
            set(1, TMP, record),
            get(nested, 1, TMP),
            text(record + 1),
            set(1, KEY, record + 2),
        ]);
    }
    let function = &mut plan.functions[edit];
    function.signature = signature;
    function.body.parameters = parameters;
    function.body.instructions = instructions;
    let fields = if source.field_references() {
        BTreeSet::from([TMP])
    } else {
        [KEY, TMP].into()
    };
    function
        .effects
        .writes_through_parameters
        .insert(ParameterId(1), fields.clone());
    if matches!(source, Source::SelectedDestination | Source::Forward(_)) {
        function
            .effects
            .writes_through_parameters
            .insert(ParameterId(2), [TMP].into());
    }
    let handler = plan.handlers.get_mut(&EDIT).unwrap();
    handler.argument_row_type = event;
    for i in [1, 2] {
        function
            .effects
            .reads
            .through_parameters
            .insert(ParameterId(i), fields.clone());
        let input = InputId(i + 2);
        handler.state.insert(ParameterId(i), input);
        plan.inputs.insert(
            input,
            InputDef {
                ty: reference,
                kind: InputKind::Reference {
                    reads: fields.clone(),
                    writes: fields.clone(),
                },
                ..plan.inputs[&InputId(0)].clone()
            },
        );
    }
    handler.effects = function.effects.clone();

    plan
}

fn check_intermediate(source: Source) {
    let plan = intermediate_plan(source);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let policy = BrowserPolicy {
        bindings: [(POLICY, 0)].into(),
        floors: [(
            ALICE,
            vec![IntegrityPattern::AuthoredBy {
                sender: Some("alice".into()),
                message_id: None,
            }],
        )]
        .into(),
        ..Default::default()
    };
    let mut world = materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
    let public = labels.public();
    let mut args = Vec::new();
    let flag = matches!(
        source,
        Source::ConditionalWrite
            | Source::AfterReturnGuard
            | Source::AfterFallthrough
            | Source::Forward(_)
    );
    let mut fields = BTreeMap::from([(FLAG.0, Datum::new(Value::Bool(flag), public.clone()))]);
    fields.insert(INDEX.0, Datum::new(Value::Int(0), public.clone()));
    for (id, name) in [(A, "alice"), (B, "second")] {
        let mut integrity = vec![author(name)];
        if matches!(source, Source::MixedOverwrite) {
            let stamp = labels
                .stamp(
                    &public,
                    &[],
                    &commonfabric_core_kernel::Operation::CustodySeal,
                )
                .unwrap();
            integrity.extend_from_slice(labels.resolve(&stamp).unwrap().integrity());
            assert!(matches!(integrity[1], IntegrityAtom::TransformedBy(_)));
        }
        let label = labels
            .intern(Label {
                integrity,
                ..Default::default()
            })
            .unwrap();
        let text = Datum::new(Value::Text(name.into()), label);
        let record = Datum::new(
            Value::Record([(KEY.0, text.clone())].into()),
            public.clone(),
        );
        fields.insert(id.0, record);
        let key = RowKey {
            relation: RECORDS,
            id: commonfabric_core_ir::identity::Id::from_bytes([id.0 as u8; 32]),
        };
        let previous = Datum::new(Value::Text("previous".into()), public.clone());
        let tmp = Datum::new(Value::Record([(KEY.0, previous)].into()), public.clone());
        world.rows.insert(
            key.clone(),
            Row {
                existence: public.clone(),
                fields: [(KEY, text), (TMP, tmp)].into(),
            },
        );
        args.push(Datum::new(
            Value::Reference(Reference::Row(key)),
            public.clone(),
        ));
    }
    args.insert(0, Datum::new(Value::Record(fields), public.clone()));
    let target = args[1].clone();
    if source.field_references() {
        for arg in &mut args[1..] {
            let Value::Reference(Reference::Row(row)) = &*arg.value else {
                unreachable!()
            };
            *arg = Datum::new(
                Value::Reference(Reference::Field {
                    row: row.clone(),
                    field: TMP,
                    writable: true,
                }),
                public.clone(),
            );
        }
    }
    let instance = commonfabric_core_ir::identity::Id::from_bytes([3; 32]);
    if matches!(source, Source::Forward(_)) {
        args.push(Datum::new(
            Value::Reference(Reference::Handle(instance)),
            public.clone(),
        ));
        world.destinations.insert(
            Destination::Member(INTERFACE, RECEIVE),
            WritePolicy {
                ceiling: public.clone(),
                integrity: None,
            },
        );
    }
    let viewer = session(&labels, "requester", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let (bindings, authority) = (Default::default(), Default::default());
    let mut evaluator =
        Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    evaluator.origin = EventOrigin::Engine;
    let mut oracle = oracle_world(&world);
    oracle.context.insert(
        ContextValue::Principal,
        oracle::Datum::new(oracle::Value::Principal("requester".into()), public.clone()),
    );
    for field in [KEY, TMP] {
        oracle.destinations.insert(
            oracle::Destination::Field(RECORDS, field),
            oracle::WritePolicy {
                ceiling: public.clone(),
                integrity: None,
            },
        );
    }
    oracle.destinations.insert(
        oracle::Destination::Member(INTERFACE, RECEIVE),
        oracle::WritePolicy {
            ceiling: public.clone(),
            integrity: None,
        },
    );
    let inputs = args
        .iter()
        .map(|arg| match &*arg.value {
            Value::Reference(Reference::Row(key)) => oracle::Datum::new(
                oracle::Value::Reference(oracle::Reference::Row(oracle::RowKey {
                    relation: key.relation,
                    id: key.id,
                })),
                public.clone(),
            ),
            Value::Reference(Reference::Field {
                row,
                field,
                writable,
            }) => oracle::Datum::new(
                oracle::Value::Reference(oracle::Reference::Field {
                    row: oracle::RowKey {
                        relation: row.relation,
                        id: row.id,
                    },
                    field: *field,
                    writable: *writable,
                }),
                public.clone(),
            ),
            Value::Reference(Reference::Handle(id)) => oracle::Datum::new(
                oracle::Value::Reference(oracle::Reference::Handle(*id)),
                public.clone(),
            ),
            _ => oracle_value(arg),
        })
        .collect();
    let run = oracle::interpret_handler(
        &plan,
        EDIT,
        inputs,
        &Environment {
            delegate: None,
            origin: EventOrigin::Engine,
            world: &oracle,
            clearance: viewer.clearance(),
            reader: None,
            library: &[(CONCAT, oracle::LibraryOp::String("concat"))].into(),
            identity: &identity,
            ingress: 1,
        },
        &mut labels,
        65536,
    )
    .unwrap();
    run.result.unwrap();
    let edits = evaluator
        .handler(EDIT, args, 1, &mut labels, 65536)
        .unwrap();
    assert_eq!(edits.len(), run.changes.len());
    for (edit, reference) in edits.iter().zip(&run.changes) {
        if let (Change::SendMember(_, _, _, event), oracle::Change::SendMember(_, _, _, other)) =
            (&edit.change, &reference.change)
        {
            assert_eq!(&oracle_value(event), other);
            continue;
        }
        let (Change::Set(_, field, value), oracle::Change::Set(_, other_field, other)) =
            (&edit.change, &reference.change)
        else {
            panic!("expected field writes")
        };
        assert_eq!(field, other_field);
        assert_eq!(&oracle_value(value), other);
    }
    if matches!(source, Source::PlainScalar) {
        assert_eq!(edits.len(), 3);
        for (edit, (text, authors)) in edits.iter().zip([
            ("second", vec![author("second")]),
            ("second", vec![author("second")]),
            ("secondsecond", vec![]),
        ]) {
            let Change::Set(_, KEY, value) = &edit.change else {
                panic!("expected plain text")
            };
            assert_eq!(*value.value, Value::Text(text.into()));
            assert_eq!(labels.resolve(&value.label).unwrap().integrity(), authors);
        }
        return;
    }
    if let Source::Forward(projection) = source {
        let receiver_plan = receiver_plan();
        let provider = verify_plan(&receiver_plan).unwrap();
        let binding = commonfabric_core_exec::members::Member {
            instance,
            plan: provider.hash(),
        };
        let (handler, event) = binding
            .resolve_send(&verified, &provider, edits.last().unwrap(), &mut labels)
            .unwrap();
        assert_eq!(handler, EDIT);
        let Value::Record(fields) = &*event.value else {
            panic!("expected message")
        };
        assert_eq!(
            *fields[&COUNT.0].value,
            Value::Bool(true),
            "LabelMeets for {projection:?}"
        );
        let expected = [author("alice")];
        assert_eq!(
            labels.resolve(&fields[&KEY.0].label).unwrap().integrity(),
            expected,
            "delivered text for {projection:?}"
        );
        let mut receiver =
            Evaluator::new(&provider, &world, &viewer, &identity, &bindings, &authority);
        receiver.origin = EventOrigin::Engine;
        let received = receiver
            .handler(handler, vec![event, target], 2, &mut labels, 65536)
            .unwrap();
        let Change::Set(_, KEY, out) = &received[0].change else {
            panic!("expected text")
        };
        assert_eq!(*out.value, Value::Text("alice".into()));
        assert_eq!(labels.resolve(&out.label).unwrap().integrity(), expected);
        return;
    }
    let (text, expected) = match source {
        Source::MixedOverwrite => ("replacement", vec![]),
        Source::Record
        | Source::ConditionalWrite
        | Source::AfterReturnGuard
        | Source::AfterFallthrough => ("alice", vec![author("alice")]),
        _ => ("second", vec![author("second")]),
    };
    let Change::Set(_, KEY, out) = &edits.last().unwrap().change else {
        panic!("expected output")
    };
    assert_eq!(*out.value, Value::Text(text.into()));
    assert_eq!(labels.resolve(&out.label).unwrap().integrity(), expected);
    for edit in &edits[..edits.len() - 1] {
        let Change::Set(_, TMP, tmp) = &edit.change else {
            panic!("expected intermediate record")
        };
        let Value::Record(fields) = &*tmp.value else {
            unreachable!()
        };
        let staged = &fields[&KEY.0];
        // Each author wrote their own name.
        let own = ["alice", "second"].map(author);
        let expected = own
            .into_iter()
            .filter(|atom| {
                matches!(atom, IntegrityAtom::AuthoredBy { sender, .. }
                    if *staged.value == Value::Text(sender.as_str().into()))
            })
            .collect::<Vec<_>>();
        assert_eq!(labels.resolve(&staged.label).unwrap().integrity(), expected);
    }
}

#[test]
fn guarded_copies_keep_the_original_position_with_linear_fuel() {
    use commonfabric_core_exec::runtime::collaborative::{TextState, TextWrite};

    let run = |count| {
        let plan = intermediate_plan(Source::GuardedPositions(count));
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let mut world = materialize(
            &BrowserPolicy {
                bindings: [(POLICY, 0)].into(),
                ..Default::default()
            },
            &plan,
            [],
            &mut labels,
            &Default::default(),
        )
        .unwrap();
        let identity = SpaceIdentity::new(&[1; 32]);
        let datum = |value| Datum::new(value, labels.public());
        let position = || Value::Record([(0, datum(Value::Number(Number::new(1.))))].into());
        let mut row = |id| {
            insert_ordered(
                &mut world,
                RECORDS,
                &identity,
                &labels,
                id,
                [(KEY, Value::Text("abc".into())), (TMP, position())],
            )
        };
        let target = row(1);
        let holder = row(2);
        let source = (holder.clone(), KEY);
        world.text.insert(
            source.clone(),
            TextState {
                floor: 7,
                ..Default::default()
            },
        );
        world
            .positions
            .insert((holder.clone(), TMP), source.clone());
        let event = datum(Value::Record(
            [
                (FLAG.0, datum(Value::Bool(true))),
                (A.0, datum(position())),
                (B.0, datum(position())),
                (INDEX.0, datum(Value::Int(0))),
            ]
            .into(),
        ));
        let args = vec![
            event,
            datum(Value::Reference(Reference::Row(target))),
            datum(Value::Reference(Reference::Row(holder))),
        ];
        let viewer = session(&labels, "reader", 0);
        let (bindings, writers) = (Default::default(), Default::default());
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let run = evaluator
            .run_handler(EDIT, args, 1, &mut labels, 65536)
            .unwrap();
        let (last, copies) = run.changes.split_last().unwrap();
        assert_eq!(copies.len(), count as usize);
        let expected = Some(TextWrite::Position { source, version: 7 });
        for copy in copies {
            assert_eq!(copy.text, expected);
        }
        // Equal offsets from the event have no binding and clear the staged position.
        assert_eq!(last.text, Some(TextWrite::Clear));
        run.fuel_used
    };
    let small = run(16);
    let large = run(256);
    assert!(large > small && large <= 16 * small);
}

#[test]
fn a_firing_preserves_only_unchanged_text_through_a_plain_field() {
    check_intermediate(Source::PlainScalar);
}

#[test]
fn a_return_in_a_branch_passes_on_nested_authorship() {
    for guarded in [false, true] {
        let mut plan = fixture();
        let boolean = plan_type(&mut plan, TypeDef::Bool);
        let string = plan_type(&mut plan, TypeDef::String);
        let inner = record_type(&mut plan, &[string]);
        let outer = record_type(&mut plan, &[inner]);
        let mut body = PureBody::new(vec![boolean, inner]);
        let record = body.record(outer, &[ValueId(1)]);
        let arm = |exit| {
            Box::new(Arm {
                arguments: vec![record],
                body: Block {
                    parameters: vec![outer],
                    result: None,
                    instructions: vec![],
                    exit,
                },
            })
        };
        let fallthrough = Exit::Yield { value: None };
        body.instructions.push(instruction(
            None,
            Operation::If {
                condition: ValueId(0),
                yes: arm(fallthrough.clone()),
                no: arm(if guarded {
                    Exit::Return {
                        value: Some(ValueId(0)),
                    }
                } else {
                    fallthrough
                }),
            },
        ));
        let function = body.finish(&mut plan, outer, record);
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let viewer = session(&labels, "reader", 0);
        let identity = SpaceIdentity::new(&[1; 32]);
        let world = world(&labels);
        let (bindings, writers) = (Default::default(), Default::default());
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let label = labels
            .intern(Label {
                integrity: vec![author("alice")],
                ..Default::default()
            })
            .unwrap();
        let text = Datum::new(Value::Text("hi".into()), label);
        let args = vec![
            Datum::new(Value::Bool(true), labels.public()),
            Datum::new(Value::Record([(KEY.0, text)].into()), labels.public()),
        ];
        let expected = oracle_run(&evaluator, function, &args, &mut labels)
            .result
            .unwrap();
        let result = evaluator
            .function(function, args, &mut labels, 65536)
            .unwrap()
            .result
            .unwrap();
        assert_eq!(oracle_value(&result), expected);
        let Value::Record(fields) = &*result.value else {
            panic!("expected outer record")
        };
        let Value::Record(fields) = &*fields[&KEY.0].value else {
            panic!("expected inner record")
        };
        let leaf = &fields[&KEY.0];
        assert_eq!(*leaf.value, Value::Text("hi".into()));
        assert_eq!(
            labels.resolve(&leaf.label).unwrap().integrity(),
            [author("alice")]
        );
    }
}

#[test]
fn a_selected_destination_keeps_nested_authorship_on_both_writes() {
    check_intermediate(Source::SelectedDestination);
}

#[test]
fn a_conditional_write_keeps_nested_authorship() {
    check_intermediate(Source::ConditionalWrite);
}

#[test]
fn a_row_write_after_an_early_return_keeps_nested_authorship() {
    check_intermediate(Source::AfterReturnGuard);
}

#[test]
fn a_direct_member_projection_after_an_early_return_keeps_its_author() {
    check_intermediate(Source::Forward(Projection::GuardedDirect));
}

#[test]
fn label_meets_after_an_early_return_finds_the_author_of_an_earlier_projection() {
    check_intermediate(Source::Forward(Projection::GuardedCheck));
}

#[test]
fn a_prebuilt_member_message_after_an_early_return_keeps_nested_authorship() {
    check_intermediate(Source::Forward(Projection::GuardedSend));
}

#[test]
fn a_fallthrough_branch_preserves_an_unrelated_copy() {
    check_intermediate(Source::AfterFallthrough);
}

#[test]
fn a_field_write_after_a_return_inside_a_loop_keeps_nested_authorship() {
    check_intermediate(Source::Forward(Projection::GuardedField));
}

#[test]
fn an_array_lookup_keeps_nested_authorship() {
    check_intermediate(Source::Forward(Projection::ArrayGet));
}

#[test]
fn indexed_row_projections_keep_authorship_across_the_scan_size_boundary() {
    let mut plan = scan_plan(false);
    let signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![ROW],
            result: ROW,
        },
    );
    let function = &mut plan.functions[1];
    function.signature = signature;
    function.body.instructions.extend([
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(
            Some(REF),
            Operation::ArrayGet {
                array: ValueId(1),
                index: ValueId(2),
                out_of_range: OutOfRange::Fault,
            },
        ),
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(3),
                field: KEY,
            },
        ),
        instruction(
            Some(ROW),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: KEY.0,
                    value: ValueId(4),
                }],
            },
        ),
    ]);
    function.body.exit = Exit::Return {
        value: Some(ValueId(5)),
    };
    function.effects.reads.fields.insert(FieldUse {
        relation: REL,
        field: KEY,
    });
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.effects = function.effects.clone();
    handler.result = ROW;
    let verb = plan.interface.verbs.get_mut(&VerbId(0)).unwrap();
    verb.effects = function.effects.clone();
    verb.result = ROW;
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut world = world(&labels);
    let (bindings, writers) = (Default::default(), Default::default());
    let first = insert_ordered(
        &mut world,
        REL,
        &identity,
        &labels,
        0,
        [(KEY, Value::Int(42))],
    );
    world
        .rows
        .get_mut(&first)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = labels
        .intern(Label {
            integrity: vec![author("alice")],
            ..Default::default()
        })
        .unwrap();
    for i in 1..=4096 {
        insert_ordered(
            &mut world,
            REL,
            &identity,
            &labels,
            i,
            [(KEY, Value::Int(0))],
        );
        if i < 4095 {
            continue;
        }
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let index = Datum::new(Value::Int(0), labels.public());
        let event = Datum::new(Value::Record([(KEY.0, index)].into()), labels.public());
        let result = evaluator
            .trace_handler(HANDLER, vec![event], 0, &mut labels, 1_000_000)
            .unwrap()
            .result
            .unwrap();
        let Value::Record(fields) = &*result.value else {
            panic!("expected the projected field")
        };
        assert_eq!(*fields[&KEY.0].value, Value::Int(42));
        assert_eq!(
            labels.resolve(&fields[&KEY.0].label).unwrap().integrity(),
            [author("alice")]
        );
    }
}

#[test]
fn a_map_lookup_keeps_nested_authorship() {
    let mut plan = fixture();
    let string = plan_type(&mut plan, TypeDef::String);
    let record = record_type(&mut plan, &[string]);
    let map = plan_type(
        &mut plan,
        TypeDef::Map {
            key: INT,
            value: record,
        },
    );
    let optional = plan_type(&mut plan, TypeDef::Optional { value: record });
    let mut body = PureBody::new(vec![INT, record]);
    let key = ValueId(0);
    let map = body.add(
        map,
        Operation::MapNew {
            entries: vec![MapEntry {
                key,
                value: ValueId(1),
            }],
        },
    );
    let lookup = body.add(optional, Operation::MapGet { map, key });
    let function = body.finish(&mut plan, optional, lookup);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let world = world(&labels);
    let (bindings, writers) = (Default::default(), Default::default());
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let label = labels
        .intern(Label {
            integrity: vec![author("alice")],
            ..Default::default()
        })
        .unwrap();
    let text = Datum::new(Value::Text("alice".into()), label);
    let args = vec![
        Datum::new(Value::Int(0), labels.public()),
        Datum::new(Value::Record([(KEY.0, text)].into()), labels.public()),
    ];
    let expected = oracle_run(&evaluator, function, &args, &mut labels)
        .result
        .unwrap();
    let result = evaluator
        .function(function, args, &mut labels, 1_000_000)
        .unwrap()
        .result
        .unwrap();
    assert_eq!(oracle_value(&result), expected);
    let Value::Record(fields) = &*result.value else {
        panic!("expected a map entry")
    };
    assert_eq!(*fields[&KEY.0].value, Value::Text("alice".into()));
    assert_eq!(
        labels.resolve(&fields[&KEY.0].label).unwrap().integrity(),
        [author("alice")]
    );
}

#[test]
fn every_projection_supplies_authorship_to_label_meets_and_member_handlers() {
    for projection in [
        Projection::Direct,
        Projection::LoopRecord,
        Projection::SelectedRow,
        Projection::SelectedRecord,
        Projection::SelectedField,
        Projection::SelectedFieldDestination,
    ] {
        check_intermediate(Source::Forward(projection));
    }
}

#[test]
fn a_literal_can_replace_authorship_and_transformation_evidence_without_a_floor() {
    check_intermediate(Source::MixedOverwrite);
}

#[test]
fn a_staged_branch_selection_keeps_nested_authorship() {
    check_intermediate(Source::SelectedRecord);
}

#[test]
fn a_staged_array_item_keeps_nested_authorship() {
    check_intermediate(Source::IndexedRecord);
}

#[test]
fn a_staged_loop_result_keeps_nested_authorship() {
    check_intermediate(Source::LoopResult);
}

#[test]
fn a_staged_unchanged_record_keeps_nested_authorship() {
    check_intermediate(Source::Record);
}

#[test]
fn a_branch_selected_row_keeps_the_authorship_of_its_field() {
    check_intermediate(Source::SelectedRow);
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
        existence: [(RECORDS, private.clone())].into(),
        field_labels: [((RECORDS, KEY), private.clone())].into(),
        policies: [(POLICY, private)].into(),
        destinations: [
            (oracle::Destination::Membership(RECORDS), write.clone()),
            (oracle::Destination::Field(RECORDS, KEY), write),
        ]
        .into(),
        context: [
            (
                ContextValue::Principal,
                oracle::Value::Principal("requester".into()),
            ),
            (ContextValue::Time, oracle::Value::Time(0)),
        ]
        .map(|(key, value)| (key, oracle::Datum::new(value, public.clone())))
        .into(),
        ..Default::default()
    };
    let mut literal = plan.clone();
    edit_with_equal_literal(&mut literal);
    let mut plain = plan.clone();
    plain_text_destination(&mut plain);
    for plan in [&plan, &literal, &plain] {
        for (origin, delegate) in [
            (EventOrigin::Engine, None),
            (EventOrigin::Session, None),
            (EventOrigin::Delegate, None),
            (EventOrigin::Delegate, Some("agent")),
        ] {
            for integrity in [vec![], vec![author("other")], vec![written_for("other")]] {
                let expected =
                    create_and_edit_with(plan, (origin, delegate), &integrity, |_, text, _| text)
                        .unwrap();
                if origin == EventOrigin::Engine
                    && plan.relations[&RECORDS].fields[&KEY].floor.is_none()
                {
                    assert_eq!(expected, [integrity.clone(), integrity.clone()]);
                }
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
                let mut world = world.clone();
                let mut args = vec![event];
                for (handler, expected) in [POST, EDIT].into_iter().zip(expected) {
                    let run = oracle::interpret_handler(
                        plan,
                        handler,
                        args.clone(),
                        &Environment {
                            delegate,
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
                    let value = match &run.changes[0].change {
                        oracle::Change::Create(key, row) if handler == POST => {
                            world.rows.insert(key.clone(), row.clone());
                            args.push(oracle::Datum::new(
                                oracle::Value::Reference(oracle::Reference::Row(key.clone())),
                                public.clone(),
                            ));
                            &row.fields[&KEY]
                        }
                        oracle::Change::Set(_, KEY, value) if handler == EDIT => value,
                        change => panic!("unexpected change {change:?}"),
                    };
                    let stored = labels.resolve(&value.label).unwrap();
                    assert_eq!(
                        stored.confidentiality(),
                        &[vec![Atom::User("requester".into())]]
                    );
                    assert_eq!(stored.integrity(), expected);
                }
            }
        }
    }
}

#[test]
fn a_session_batch_keeps_authorship_through_a_loop_with_linear_work() {
    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let text = plan_type(&mut plan, TypeDef::String);
    let row = record_type(&mut plan, &[text]);
    let array = plan_type(&mut plan, TypeDef::Array { element: row });
    let event = record_type(&mut plan, &[array, row]);
    let output = record_type(&mut plan, &[text, text, row]);
    let zero = plan_constant(&mut plan, INT, Literal::Int { value: 0 });
    let one = plan_constant(&mut plan, INT, Literal::Int { value: 1 });

    // The loop projects the same batch on every iteration. The indexed row
    // leaves through the helper and then a local in its caller.
    let mut helper = PureBody::new(vec![event]);
    let start = helper.constant(INT, zero);
    let mut body = PureBody::new(vec![event, INT]);
    let rows = body.add(
        array,
        Operation::RecordGet {
            record: ValueId(0),
            field: 0,
        },
    );
    let item = body.array_get(row, rows, ValueId(1));
    let step = body.constant(INT, one);
    let next = body.add(
        INT,
        Operation::IntArithmetic {
            op: Arithmetic::Add,
            left: ValueId(1),
            right: step,
        },
    );
    let len = body.add(INT, Operation::ArrayLen { array: rows });
    let more = body.add(
        boolean,
        Operation::IntCompare {
            op: Comparison::Less,
            left: next,
            right: len,
        },
    );
    let last = helper.add(
        row,
        Operation::Loop {
            initial: vec![ValueId(0), start],
            body: Box::new(Block {
                parameters: body.parameters,
                instructions: body.instructions,
                result: Some(row),
                exit: Exit::BranchIf {
                    condition: more,
                    yes: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments: vec![ValueId(0), next],
                    },
                    no: Branch {
                        depth: 0,
                        kind: BranchKind::Leave,
                        arguments: vec![item],
                    },
                },
            }),
        },
    );
    let helper = helper.finish(&mut plan, row, last);
    let mut caller = PureBody::new(vec![event]);
    let original = caller.add(
        row,
        Operation::RecordGet {
            record: ValueId(0),
            field: 1,
        },
    );
    let direct = caller.add(
        text,
        Operation::RecordGet {
            record: original,
            field: 0,
        },
    );
    let last = caller.add(
        row,
        Operation::Call {
            function: helper,
            arguments: vec![ValueId(0)],
        },
    );
    let local = LocalId(0);
    let store = caller.instructions.len();
    let saved = caller.add(row, Operation::LocalGet { local });
    let selected = caller.add(
        text,
        Operation::RecordGet {
            record: saved,
            field: 0,
        },
    );
    let result = caller.record(output, &[direct, selected, saved]);
    caller.instructions.insert(
        store,
        instruction(None, Operation::LocalSet { local, value: last }),
    );
    let function = caller.finish(&mut plan, output, result);
    plan.functions[function.0 as usize].locals.push(row);
    plan.functions[function.0 as usize].calls.insert(helper);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "alice", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let world = world(&labels);
    let (bindings, writers) = (Default::default(), Default::default());
    let mut evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    evaluator.origin = EventOrigin::Session;
    let authored = labels
        .intern(Label {
            integrity: vec![author("alice")],
            ..Default::default()
        })
        .unwrap();
    let mut run = |count| {
        let rows: Vec<_> = (0..count)
            .map(|i| {
                let leaf = Datum::new(
                    Value::Text(Text::from(i.to_string().as_str())),
                    authored.clone(),
                );
                Datum::new(Value::Record([(0, leaf)].into()), authored.clone())
            })
            .collect();
        let last = rows.last().unwrap().clone();
        let batch = Datum::new(Value::Array(rows), labels.public());
        let event = Datum::new(
            Value::Record([(0, batch), (1, last)].into()),
            labels.public(),
        );
        let expected = interpret(
            &plan,
            function,
            vec![oracle_value(&event)],
            &Environment {
                delegate: None,
                origin: EventOrigin::Session,
                world: &oracle_world(&world),
                clearance: viewer.clearance(),
                reader: None,
                library: &BTreeMap::new(),
                identity: &identity,
                ingress: 0,
            },
            &mut labels,
            1_000_000,
        )
        .unwrap();
        let run = evaluator
            .function(function, vec![event], &mut labels, 1_000_000)
            .unwrap();
        let result = run.result.unwrap();
        assert_eq!(oracle_value(&result), expected.result.unwrap());
        let Value::Record(fields) = &*result.value else {
            panic!("expected projections")
        };
        let Value::Record(last) = &*fields[&2].value else {
            panic!("expected the last row")
        };
        assert_eq!(
            *fields[&0].value,
            Value::Text(Text::from((count - 1).to_string().as_str()))
        );
        for leaf in [&fields[&0], &fields[&1], &last[&0]] {
            assert_eq!(leaf.value, fields[&0].value);
            assert_eq!(
                labels.resolve(&leaf.label).unwrap().integrity(),
                [author("alice")]
            );
        }
        [run.fuel_used, expected.fuel_used]
    };
    let small = run(250);
    let large = run(500);
    for (small, large) in small.into_iter().zip(large) {
        assert!(large > small && large <= 2 * small);
    }
}

#[test]
fn mutations_through_either_alias_keep_nested_authorship() {
    for through_selected in [false, true] {
        check_alias_push(through_selected);
    }
}

fn check_alias_push(through_selected: bool) {
    let mut plan = fixture();
    let text = plan_type(&mut plan, TypeDef::String);
    let row = record_type(&mut plan, &[text]);
    let array = plan_type(&mut plan, TypeDef::Array { element: row });
    let nested = plan_type(&mut plan, TypeDef::Array { element: array });
    let mut body = PureBody::new(vec![row, INT]);
    let item = ValueId(0);
    let zero = ValueId(1);
    let original = body.add(
        array,
        Operation::ArrayNew {
            elements: vec![item],
        },
    );
    let wrapper = body.add(
        nested,
        Operation::ArrayNew {
            elements: vec![original],
        },
    );
    let selected = body.array_get(array, wrapper, zero);
    body.add(
        INT,
        Operation::ArrayPush {
            array: if through_selected { selected } else { original },
            value: item,
        },
    );
    let slice = body.add(
        array,
        Operation::ArraySlice {
            array: selected,
            start: zero,
            end: None,
        },
    );
    let both = body.add(
        array,
        Operation::ArrayConcat {
            arrays: vec![slice, original],
        },
    );
    let function = body.finish(&mut plan, array, both);
    let mut labels = LabelDictionary::new();
    let args = vec![
        authored_row(&mut labels, "hi"),
        Datum::new(Value::Int(0), labels.public()),
    ];
    let result = differential_result(&plan, function, args, &mut labels);
    let Value::Array(items) = &*result.value else {
        panic!("expected both arrays")
    };
    assert_eq!(items.len(), 4);
    for item in items {
        assert_authored_row(&labels, item, "hi");
    }
}

fn differential_result(
    plan: &ExecutablePlan,
    function: FunctionId,
    args: Vec<Datum>,
    labels: &mut LabelDictionary,
) -> Datum {
    differential(plan, function, args, labels).unwrap()
}

/// Runs a function in the engine and in the reference and compares the results.
pub(super) fn differential(
    plan: &ExecutablePlan,
    function: FunctionId,
    args: Vec<Datum>,
    labels: &mut LabelDictionary,
) -> Result<Datum, commonfabric_core_exec::runtime::RunFault> {
    let verified = verify_plan(plan).unwrap();
    let viewer = session(labels, "alice", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let world = world(labels);
    let (bindings, writers) = (Default::default(), Default::default());
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let expected = oracle_run(&evaluator, function, &args, labels);
    let run = evaluator
        .function(function, args, labels, 1_000_000)
        .unwrap();
    assert_eq!(run.bound, None);
    assert_eq!(run.fuel_used, expected.fuel_used);
    assert_eq!(run.fuel_label, expected.fuel_label);
    match (run.result, expected.result) {
        (Ok(result), Ok(expected)) => {
            assert_eq!(oracle_value(&result), expected);
            Ok(result)
        }
        (Err(actual), Err(expected)) => {
            assert_eq!(actual.label, expected.label);
            assert_eq!(
                format!("{:?}", actual.fault),
                format!("{:?}", expected.fault)
            );
            Err(actual.fault)
        }
        (actual, expected) => panic!("{actual:?}, not {expected:?}"),
    }
}

fn authored_row(labels: &mut LabelDictionary, text: &str) -> Datum {
    let label = labels
        .intern(Label {
            integrity: vec![author("alice")],
            ..Default::default()
        })
        .unwrap();
    let leaf = Datum::new(Value::Text(text.into()), label);
    Datum::new(Value::Record([(0, leaf)].into()), labels.public())
}

fn assert_authored_row(labels: &LabelDictionary, row: &Datum, text: &str) {
    let Value::Record(fields) = &*row.value else {
        panic!("expected a row")
    };
    assert_eq!(*fields[&0].value, Value::Text(text.into()));
    assert_eq!(
        labels.resolve(&fields[&0].label).unwrap().integrity(),
        [author("alice")]
    );
}

#[test]
fn a_guarded_push_keeps_the_author_of_the_inserted_record() {
    check_guarded_push(false);
}

#[test]
fn a_guarded_helper_push_keeps_the_author_of_the_inserted_record() {
    check_guarded_push(true);
}

fn check_guarded_push(through_helper: bool) {
    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let text = plan_type(&mut plan, TypeDef::String);
    let row = record_type(&mut plan, &[text]);
    let array = plan_type(&mut plan, TypeDef::Array { element: row });
    let push = Operation::ArrayPush {
        array: ValueId(0),
        value: ValueId(1),
    };
    let helper = through_helper.then(|| {
        let mut body = PureBody::new(vec![array, row]);
        let length = body.add(INT, push.clone());
        body.finish(&mut plan, INT, length)
    });
    let mutation = match helper {
        Some(function) => Operation::Call {
            function,
            arguments: vec![ValueId(0), ValueId(1)],
        },
        None => push,
    };
    let mut body = PureBody::new(vec![boolean, row, row]);
    let original = body.add(array, Operation::ArrayNew { elements: vec![] });
    let arm = |item| {
        Box::new(Arm {
            arguments: vec![original, item],
            body: Block {
                parameters: vec![array, row],
                result: None,
                instructions: vec![instruction(Some(INT), mutation.clone())],
                exit: Exit::Yield { value: None },
            },
        })
    };
    body.instructions.push(instruction(
        None,
        Operation::If {
            condition: ValueId(0),
            yes: arm(ValueId(1)),
            no: arm(ValueId(2)),
        },
    ));
    let function = body.finish(&mut plan, array, original);
    plan.functions[function.0 as usize].calls.extend(helper);
    let mut labels = LabelDictionary::new();
    for (flag, expected) in [(true, "left"), (false, "right")] {
        let args = vec![
            Datum::new(Value::Bool(flag), labels.public()),
            authored_row(&mut labels, "left"),
            authored_row(&mut labels, "right"),
        ];
        let result = differential_result(&plan, function, args, &mut labels);
        let Value::Array(items) = &*result.value else {
            panic!("expected an array")
        };
        assert_eq!(items.len(), 1);
        assert_authored_row(&labels, &items[0], expected);
    }
}

#[test]
fn freezing_selected_arrays_charges_the_same_fuel_for_shared_and_independent_values() {
    use commonfabric_core_exec::runtime::RunFault;

    let mut plan = fixture();
    let text = plan_type(&mut plan, TypeDef::String);
    let row = record_type(&mut plan, &[text]);
    let array = plan_type(&mut plan, TypeDef::Array { element: row });
    let batches = plan_type(&mut plan, TypeDef::Array { element: array });
    let mut body = PureBody::new(vec![batches, INT, INT]);
    let first = body.array_get(array, ValueId(0), ValueId(1));
    let second = body.array_get(array, ValueId(0), ValueId(2));
    let result = body.add(
        batches,
        Operation::ArrayNew {
            elements: vec![first, second],
        },
    );
    let function = body.finish(&mut plan, batches, result);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "alice", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let world = world(&labels);
    let (bindings, writers) = (Default::default(), Default::default());
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let env = Environment {
        delegate: None,
        origin: Default::default(),
        world: &oracle_world(&world),
        clearance: viewer.clearance(),
        reader: None,
        library: &BTreeMap::new(),
        identity: &identity,
        ingress: 0,
    };
    let batches = (0..2)
        .map(|_| {
            Datum::new(
                Value::Array(vec![authored_row(&mut labels, "a")]),
                labels.public(),
            )
        })
        .collect();
    let input = Datum::new(Value::Array(batches), labels.public());
    // Selecting index zero twice shares the batch in both interpreters.
    let mut run = |index, budget| {
        let args = vec![
            input.clone(),
            Datum::new(Value::Int(0), labels.public()),
            Datum::new(Value::Int(index), labels.public()),
        ];
        let expected = interpret(
            &plan,
            function,
            args.iter().map(oracle_value).collect(),
            &env,
            &mut labels,
            budget,
        )
        .unwrap();
        let actual = evaluator
            .function(function, args, &mut labels, budget)
            .unwrap();
        assert_eq!(actual.fuel_used, expected.fuel_used);
        match (&actual.result, &expected.result) {
            (Ok(value), Ok(reference)) => assert_eq!(&oracle_value(value), reference),
            (Err(error), Err(reference)) => {
                assert_eq!(error.fault, RunFault::FuelExhausted);
                assert_eq!(reference.fault, oracle::RunFault::FuelExhausted);
            }
            _ => panic!("interpreters disagree at budget {budget}"),
        }
        expected
    };
    let independent = run(1, 1_000_000);
    assert!(independent.result.is_ok());
    let fuel = independent.fuel_used;
    assert_eq!(run(0, fuel), independent);
    assert_eq!(run(1, fuel), independent);
    let exhausted = run(1, fuel - 1);
    assert!(exhausted.result.is_err());
    assert_eq!(run(0, fuel - 1), exhausted);
}

#[test]
fn freezing_repeated_selected_batches_shares_the_immutable_snapshot() {
    let mut plan = fixture();
    let text = plan_type(&mut plan, TypeDef::String);
    let row = record_type(&mut plan, &[text]);
    let array = plan_type(&mut plan, TypeDef::Array { element: row });
    let batches = plan_type(&mut plan, TypeDef::Array { element: array });
    let mut body = PureBody::new(vec![batches, INT]);
    let selected = body.array_get(array, ValueId(0), ValueId(1));
    let repeated = body.add(
        batches,
        Operation::ArrayNew {
            elements: vec![selected; 500],
        },
    );
    let function = body.finish(&mut plan, batches, repeated);
    let mut labels = LabelDictionary::new();
    let rows = (0..80)
        .map(|i| authored_row(&mut labels, &i.to_string()))
        .collect();
    let batch = Datum::new(Value::Array(rows), labels.public());
    let args = vec![
        Datum::new(Value::Array(vec![batch]), labels.public()),
        Datum::new(Value::Int(0), labels.public()),
    ];
    let result = differential_result(&plan, function, args, &mut labels);
    let Value::Array(batches) = &*result.value else {
        panic!("expected batches")
    };
    assert_eq!(batches.len(), 500);
    for batch in batches {
        assert!(std::rc::Rc::ptr_eq(&batch.value, &batches[0].value));
        let Value::Array(rows) = &*batch.value else {
            panic!("expected rows")
        };
        assert_eq!(rows.len(), 80);
        for (i, row) in rows.iter().enumerate() {
            assert_authored_row(&labels, row, &i.to_string());
        }
    }
}

#[test]
fn array_set_returns_the_live_destination_on_both_paths() {
    for selected in [false, true] {
        let mut plan = fixture();
        let array = plan_type(&mut plan, TypeDef::Array { element: INT });
        let nested = plan_type(&mut plan, TypeDef::Array { element: array });
        let mut body = PureBody::new(vec![INT, INT]);
        let zero = ValueId(0);
        let one = ValueId(1);
        let original = body.add(
            array,
            Operation::ArrayNew {
                elements: vec![zero],
            },
        );
        let destination = if selected {
            let wrapper = body.add(
                nested,
                Operation::ArrayNew {
                    elements: vec![original],
                },
            );
            body.array_get(array, wrapper, zero)
        } else {
            original
        };
        let updated = body.add(
            array,
            Operation::ArraySet {
                array: destination,
                index: zero,
                value: one,
            },
        );
        let len = body.add(INT, Operation::ArrayLen { array: updated });
        body.add(
            INT,
            Operation::ArrayPush {
                array: updated,
                value: len,
            },
        );
        let function = body.finish(&mut plan, array, original);
        let mut labels = LabelDictionary::new();
        let args = vec![
            Datum::new(Value::Int(0), labels.public()),
            Datum::new(Value::Int(1), labels.public()),
        ];
        let result = differential_result(&plan, function, args, &mut labels);
        let Value::Array(items) = &*result.value else {
            panic!("expected the updated array")
        };
        assert_eq!(items.len(), 2);
        assert_eq!(*items[0].value, Value::Int(1));
        assert_eq!(*items[1].value, Value::Int(1));
    }
}

#[test]
fn map_replacement_and_set_enumeration_keep_the_authors_of_keys_and_values() {
    let mut plan = fixture();
    let text = plan_type(&mut plan, TypeDef::String);
    let row = record_type(&mut plan, &[text]);
    let map_ty = plan_type(
        &mut plan,
        TypeDef::Map {
            key: text,
            value: row,
        },
    );
    let set_ty = plan_type(&mut plan, TypeDef::Set { element: text });
    let pair = record_type(&mut plan, &[text, row]);
    let entries = plan_type(&mut plan, TypeDef::Array { element: pair });
    let values = plan_type(&mut plan, TypeDef::Array { element: text });
    let output = record_type(&mut plan, &[entries, values]);
    let mut body = PureBody::new(vec![row, row]);
    let map = body.add(map_ty, Operation::MapNew { entries: vec![] });
    let set = body.add(set_ty, Operation::SetNew { values: vec![] });
    let key = body.add(
        text,
        Operation::RecordGet {
            record: ValueId(0),
            field: 0,
        },
    );
    let mut block = PureBody::new(vec![map_ty, set_ty, text, row, row]);
    for value in [ValueId(3), ValueId(4)] {
        block.add(
            map_ty,
            Operation::MapSet {
                map: ValueId(0),
                key: ValueId(2),
                value,
            },
        );
    }
    block.add(
        set_ty,
        Operation::SetAdd {
            set: ValueId(1),
            value: ValueId(2),
        },
    );
    let mutation = body.instructions.len();
    let pairs = body.add(entries, Operation::MapEntries { map });
    let keys = body.add(values, Operation::SetValues { set });
    let result = body.record(output, &[pairs, keys]);
    body.instructions.insert(
        mutation,
        instruction(
            None,
            Operation::Block {
                arm: Box::new(Arm {
                    arguments: vec![map, set, key, ValueId(0), ValueId(1)],
                    body: Block {
                        parameters: block.parameters,
                        instructions: block.instructions,
                        result: None,
                        exit: Exit::Yield { value: None },
                    },
                }),
            },
        ),
    );
    let function = body.finish(&mut plan, output, result);
    let mut labels = LabelDictionary::new();
    let args = vec![
        authored_row(&mut labels, "key"),
        authored_row(&mut labels, "replacement"),
    ];
    let result = differential_result(&plan, function, args, &mut labels);
    let Value::Record(fields) = &*result.value else {
        panic!("expected enumerations")
    };
    let (Value::Array(pairs), Value::Array(keys)) = (&*fields[&0].value, &*fields[&1].value) else {
        panic!("expected arrays")
    };
    assert_eq!((pairs.len(), keys.len()), (1, 1));
    let Value::Record(pair) = &*pairs[0].value else {
        panic!("expected a map entry")
    };
    for key in [&pair[&0], &keys[0]] {
        assert_eq!(*key.value, Value::Text("key".into()));
        assert_eq!(
            labels.resolve(&key.label).unwrap().integrity(),
            [author("alice")]
        );
    }
    assert_authored_row(&labels, &pair[&1], "replacement");
}

// The label of the presence stays on a value that the field holds, and the
// evidence about the value stays valid.
#[test]
fn an_optional_field_of_a_record_holds_its_value_with_the_label_of_its_presence() {
    let mut plan = fixture();
    let optional = plan_type(&mut plan, TypeDef::Optional { value: INT });
    let sparse = FieldType {
        optional: true,
        ..field(INT)
    };
    let record = TypeDef::Record {
        fields: [(0, sparse)].into(),
    };
    let record = plan_type(&mut plan, record);
    let both = record_type(&mut plan, &[record, record]);
    let mut body = PureBody::new(vec![optional, optional]);
    let built = body.record(record, &[ValueId(0)]);
    let changed = Operation::RecordWith {
        record: built,
        fields: vec![RecordEntry {
            field: 0,
            value: ValueId(1),
        }],
    };
    let changed = body.add(record, changed);
    let result = body.record(both, &[built, changed]);
    let function = body.finish(&mut plan, both, result);

    let mut labels = LabelDictionary::new();
    let secret = vec![vec![Atom::User("alice".into())]];
    let evidence = vec![IntegrityAtom::RepresentsPrincipal {
        subject: "alice".into(),
    }];
    let [presence, content, expected] = [
        (secret.clone(), vec![]),
        (vec![], evidence.clone()),
        (secret, evidence),
    ]
    .map(|(confidentiality, integrity)| {
        let label = Label {
            confidentiality,
            integrity,
        };
        labels.intern(label).unwrap()
    });
    let present = |n| {
        let value = Datum::new(Value::Int(n), content.clone());
        Datum::new(Value::Some(value), presence.clone())
    };
    let absent = Datum::new(Value::Undefined, presence.clone());
    for (args, held) in [
        ([present(1), present(2)], [Some(1), Some(2)]),
        ([absent.clone(), present(2)], [None, Some(2)]),
        ([present(1), absent.clone()], [Some(1), None]),
    ] {
        let result = differential_result(&plan, function, args.into(), &mut labels);
        for (index, held) in held.into_iter().enumerate() {
            let Value::Record(records) = &*result.value else {
                panic!("expected both records")
            };
            let Value::Record(fields) = &*records[&(index as u32)].value else {
                panic!("expected a record")
            };
            let held = held.map(|n| Datum::new(Value::Int(n), expected.clone()));
            assert_eq!(fields[&0], held.unwrap_or_else(|| absent.clone()));
        }
    }
}

#[test]
fn a_pattern_reference_keeps_the_authors_of_its_bindings_through_a_list_and_record_with() {
    let mut plan = fixture();
    let message = message_type(&mut plan);
    plan.interface
        .requires
        .insert(INTERFACE, receive_contract(message));
    let use_id = SubPlanUseId(0);
    plan.sub_plans.insert(
        use_id,
        SubPlanUse {
            target: SubPlanTarget::Reference {
                interface: INTERFACE,
            },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
            site: SiteId([0; 32]),
        },
    );
    let reference = plan_type(
        &mut plan,
        TypeDef::Reference {
            kind: RefKind::PatternRef {
                interface: INTERFACE,
            },
        },
    );
    let pair = record_type(&mut plan, &[reference, reference]);
    let array = plan_type(&mut plan, TypeDef::Array { element: pair });
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let output = record_type(&mut plan, &[boolean, boolean]);
    let mut body = PureBody::new(vec![reference, reference, INT]);
    let original = body.record(pair, &[ValueId(0), ValueId(0)]);
    let wrapper = body.add(
        array,
        Operation::ArrayNew {
            elements: vec![original],
        },
    );
    let selected = body.array_get(pair, wrapper, ValueId(2));
    let updated = body.add(
        pair,
        Operation::RecordWith {
            record: selected,
            fields: vec![RecordEntry {
                field: 1,
                value: ValueId(0),
            }],
        },
    );
    let equal = [0, 1].map(|field| {
        let left = body.add(
            reference,
            Operation::RecordGet {
                record: updated,
                field,
            },
        );
        body.add(
            boolean,
            Operation::RefEq {
                left,
                right: ValueId(1),
            },
        )
    });
    let result = body.record(output, &equal);
    let function = body.finish(&mut plan, output, result);
    let mut labels = LabelDictionary::new();
    let authored = authored_row(&mut labels, "hi");
    let plain = Datum::new(
        Value::Record([(0, Datum::new(Value::Text("hi".into()), labels.public()))].into()),
        labels.public(),
    );
    let bound = |row| {
        Datum::new(
            Value::Reference(Reference::Pattern {
                use_id,
                bindings: [(InputId(0), row)].into(),
            }),
            labels.public(),
        )
    };
    let args = vec![
        bound(authored),
        bound(plain),
        Datum::new(Value::Int(0), labels.public()),
    ];
    let result = differential_result(&plan, function, args, &mut labels);
    let Value::Record(fields) = &*result.value else {
        panic!("expected comparisons")
    };
    // The other reference binds the same text without an author.
    assert_eq!(*fields[&0].value, Value::Bool(false));
    assert_eq!(*fields[&1].value, Value::Bool(false));
}

fn choices(
    plan: &mut ExecutablePlan,
    element: TypeId,
    ty: TypeId,
    operator: Operator,
) -> (InputId, QueryId) {
    let array = plan_type(plan, TypeDef::Array { element });
    let input = InputId(0);
    plan.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: array,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let query = QueryId(1);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: element,
                    operator: Operator::Input {
                        input,
                        arguments: Default::default(),
                    },
                },
                QueryNode {
                    row_type: ty,
                    operator,
                },
            ],
            output: edge(1, ty),
            inputs: [ViewInput::Binding { input }].into(),
            identity: ElementIdentity::Untraced,
            ..point_query()
        },
    );
    (input, query)
}

#[test]
fn a_query_keeps_the_common_author_of_the_text_it_chooses() {
    use commonfabric_core_exec::{eval::OutputRow, runtime::QueryOrder};

    let mut plan = fixture();
    let text = plan_type(&mut plan, TypeDef::String);
    let group = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(text)), (COUNT, field(text))].into(),
        },
    );
    let key_fn = PureBody::new(vec![text]).finish(&mut plan, text, ValueId(0));
    let all = plan_constant(
        &mut plan,
        text,
        Literal::String {
            value: "all".into(),
        },
    );
    let mut constant = PureBody::new(vec![text]);
    let literal = constant.constant(text, all);
    let single = constant.finish(&mut plan, text, literal);
    let site = SiteId([35; 32]);
    let from = edge(0, text);
    let reduce = |key, kind| Operator::Group {
        from: from.clone(),
        key,
        site,
        aggregates: [(
            COUNT,
            Aggregate {
                kind,
                value: Some(key_fn),
                predicate: None,
                empty: None,
            },
        )]
        .into(),
    };
    for (name, ty, operator) in [
        ("key", group, reduce(key_fn, AggregateKind::Min)),
        ("min", group, reduce(single, AggregateKind::Min)),
        ("max", group, reduce(single, AggregateKind::Max)),
        (
            "distinct",
            text,
            Operator::Distinct {
                from: from.clone(),
                key: key_fn,
                site,
            },
        ),
        (
            "first",
            text,
            Operator::FirstRows {
                from: from.clone(),
                key: key_fn,
                compare: None,
                site,
            },
        ),
    ] {
        let (input, query) = choices(&mut plan, text, ty, operator);
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let identity = SpaceIdentity::new(&[5; 32]);
        let world = world(&labels);
        let authority = Default::default();
        let reader = session(&labels, "bea", 0);
        let other = session(&labels, "ada", 0);
        for (writers, private, expected) in [
            (["ada", "ada"], false, vec![author("ada")]),
            (["ada", "bea"], false, vec![]),
            (["bea", "ada"], false, vec![]),
            (["ada", "bea"], true, vec![author("ada")]),
        ] {
            let rows = writers.into_iter().enumerate().map(|(i, writer)| {
                let label = labels
                    .intern(Label {
                        confidentiality: if private && i == 1 {
                            vec![vec![Atom::User("bea".into())]]
                        } else {
                            vec![]
                        },
                        integrity: vec![author(writer)],
                    })
                    .unwrap();
                OutputRow {
                    id: key(&identity, i as u64).id,
                    order: std::rc::Rc::new(QueryOrder::Ordinal(i as u64)),
                    record: Datum::new(
                        Value::Text(
                            if private && i == 1 {
                                if name == "max" { "earlier" } else { "other" }
                            } else {
                                "note"
                            }
                            .into(),
                        ),
                        label,
                    ),
                }
            });
            let bindings = [(input, rows.collect())].into();
            let mut read =
                |viewer| {
                    Evaluator::new(&verified, &world, viewer, &identity, &bindings, &authority)
                        .query(query, &[], &mut labels, 65_536, &mut Default::default())
                };
            if private {
                assert!(matches!(read(&other), Err(Refusal::Denied(_))), "{name}");
            }
            let result = read(&reader).unwrap();
            assert_eq!(
                result.rows.len(),
                if private && !matches!(name, "min" | "max") {
                    2
                } else {
                    1
                }
            );
            let row = &result.rows[0];
            let check = |value: &Datum| {
                assert_eq!(*value.value, Value::Text("note".into()));
                let label = labels.resolve(&value.label).unwrap();
                assert_eq!(label.integrity(), expected, "{name} {writers:?}");
                assert_eq!(
                    label.confidentiality().len(),
                    usize::from(private),
                    "{name}"
                );
            };
            if ty == group {
                if name == "key" {
                    check(row.field(KEY).unwrap());
                }
                check(row.field(COUNT).unwrap());
            } else {
                check(&row.record);
            }
        }
    }
}

#[test]
fn a_distinct_zero_keeps_its_author_only_if_its_encoding_is_unchanged() {
    use commonfabric_core_exec::{eval::OutputRow, runtime::QueryOrder};

    let mut plan = fixture();
    let number = plan_type(&mut plan, TypeDef::Number);
    let by = PureBody::new(vec![number]).finish(&mut plan, number, ValueId(0));
    let (input, query) = choices(
        &mut plan,
        number,
        number,
        Operator::Distinct {
            from: edge(0, number),
            key: by,
            site: SiteId([35; 32]),
        },
    );
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let reader = session(&labels, "bea", 0);
    let identity = SpaceIdentity::new(&[5; 32]);
    let world = world(&labels);
    let authority = Default::default();
    let ada = labels
        .intern(Label {
            integrity: vec![author("ada")],
            ..Default::default()
        })
        .unwrap();
    for zero in [0.0, -0.0] {
        let row = OutputRow {
            id: key(&identity, 0).id,
            order: std::rc::Rc::new(QueryOrder::Ordinal(0)),
            record: Datum::new(Value::Number(Number::new(zero)), ada.clone()),
        };
        let bindings = [(input, vec![row])].into();
        let evaluator =
            Evaluator::new(&verified, &world, &reader, &identity, &bindings, &authority);
        let output = evaluator
            .query(query, &[], &mut labels, 65_536, &mut Default::default())
            .unwrap();
        let record = &output.rows[0].record;
        assert_eq!(*record.value, Value::Number(Number::new(0.0)));
        assert_eq!(record.label == ada, zero.is_sign_positive());
    }
}
