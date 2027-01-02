//! Which handlers can use the rows of the page for an immediate drawing.

use super::*;
use crate::{Needs, predictable};

fn admits(plan: &ExecutablePlan) -> bool {
    predictable(plan, HANDLE, |_| true)
}

#[test]
fn a_predictable_write_can_replace_an_earlier_press_only_if_it_sets_one_value() {
    for (parameter, operation) in [
        (
            REF_PARAM,
            Operation::RowSet {
                row: ValueId(1),
                field: FIELD,
                value: ValueId(3),
            },
        ),
        (
            FIELD_PARAM,
            Operation::FieldSet {
                reference: ValueId(2),
                value: ValueId(3),
            },
        ),
    ] {
        let mut plan = query_fixture();
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        plan.handlers.get_mut(&HANDLE).unwrap().bound = true;
        let event = event_mut(&mut plan);
        event.target = EventBindingTarget::Handler { handler: HANDLE };
        event.prediction = Prediction::Predict {
            holes: Default::default(),
        };
        let writer = &mut plan.functions[0];
        writer
            .effects
            .writes_through_parameters
            .insert(parameter, [FIELD].into());
        plan.handlers.get_mut(&HANDLE).unwrap().effects = writer.effects.clone();
        writer.body.instructions.push(instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ));
        for writes in 1..=2 {
            plan.functions[0]
                .body
                .instructions
                .push(instruction(None, operation.clone()));
            let verified = verify_plan(&plan).unwrap();
            assert!(admits(&plan));
            assert!(!verified.speculative_setter(RECEIVE));
            assert_eq!(verified.speculative_setter(HANDLE), writes == 1);
            assert!(!verified.person_input(HANDLE, FIELD));
        }
    }
}

/// A policy that asks who wrote a value.
fn asks_for_evidence(plan: &mut ExecutablePlan) {
    let policy = plan.policies.get_mut(&POLICY).unwrap();
    policy.integrity = IntegrityExpr::Any { terms: vec![] };
}

/// The browser can check who may read a value. It cannot check who wrote it.
#[test]
fn a_policy_about_readers_alone_leaves_a_write_predictable() {
    let mut plan = fixture();
    let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
    effects.creates.insert(RELATION);
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.policies.write_ceiling = Some(POLICY);
    relation.policies.declared_floor = Some(POLICY);
    relation.fields.get_mut(&FIELD).unwrap().floor = Some(POLICY);
    assert!(admits(&plan));
    asks_for_evidence(&mut plan);
    assert!(!admits(&plan));

    let atom = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![],
        guards: Default::default(),
        evidence: Default::default(),
    };
    for declare in [
        |policy: &mut PolicyDef, atom| policy.authorship = Some(atom),
        |policy: &mut PolicyDef, atom| policy.represented_principal = Some(atom),
        |policy: &mut PolicyDef, _| {
            policy.authorized_writers = Some(Confidentiality {
                clauses: Default::default(),
            })
        },
    ] {
        let policy = plan.policies.get_mut(&POLICY).unwrap();
        policy.integrity = IntegrityExpr::None;
        let plain = policy.clone();
        declare(policy, atom.clone());
        assert!(!admits(&plan));
        plan.policies.insert(POLICY, plain);
        assert!(admits(&plan));
    }
}

/// Only the server applies the rules of a module policy.
#[test]
fn a_module_policy_keeps_a_write_from_being_predictable() {
    let mut plan = fixture();
    let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
    effects.creates.insert(RELATION);
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.fields.get_mut(&FIELD).unwrap().floor = Some(POLICY);
    assert!(admits(&plan));
    let clauses = &mut plan.policies.get_mut(&POLICY).unwrap().confidentiality;
    clauses.clauses.insert(PolicyClause {
        alternatives: [PolicyAtom {
            kind: atom_kind::MODULE_POLICY,
            parameters: vec![],
            guards: Default::default(),
            evidence: Default::default(),
        }]
        .into(),
    });
    assert!(!admits(&plan));
}

/// A field can name several rules. The server checks all of them.
#[test]
fn a_rule_beside_another_one_can_ask_for_evidence() {
    let rules: [fn(&mut FieldDef) -> &mut Option<PolicyId>; 3] = [
        |field| &mut field.floor,
        |field| &mut field.write_ceiling,
        |field| &mut field.ty.requires_integrity,
    ];
    for asks in rules {
        let mut plan = fixture();
        let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
        effects.creates.insert(RELATION);
        let readers = PolicyId(POLICY.0 + 1);
        plan.policies
            .insert(readers, plan.policies[&POLICY].clone());
        asks_for_evidence(&mut plan);
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let field = relation.fields.get_mut(&FIELD).unwrap();
        for rule in rules {
            *rule(field) = Some(readers);
        }
        assert!(admits(&plan));
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        *asks(relation.fields.get_mut(&FIELD).unwrap()) = Some(POLICY);
        assert!(!admits(&plan));
    }
}

#[test]
fn a_write_through_an_input_must_fit_every_relation_of_its_row_type() {
    for parameter in [REF_PARAM, FIELD_PARAM] {
        let mut plan = fixture();
        asks_for_evidence(&mut plan);
        let other = RelationId(1);
        plan.relations
            .insert(other, plan.relations[&RELATION].clone());
        plan.handlers
            .get_mut(&HANDLE)
            .unwrap()
            .effects
            .writes_through_parameters
            .insert(parameter, [FIELD].into());
        assert!(admits(&plan));
        let relation = plan.relations.get_mut(&other).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().floor = Some(POLICY);
        assert!(!admits(&plan));
        let relation = plan.relations.get_mut(&other).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().floor = None;
        relation.fields.get_mut(&FIELD).unwrap().write_ceiling = Some(POLICY);
        assert!(!admits(&plan));
        let relation = plan.relations.get_mut(&other).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().write_ceiling = None;
        relation.policies.write_ceiling = Some(POLICY);
        assert!(!admits(&plan));
        plan.relations
            .get_mut(&other)
            .unwrap()
            .policies
            .write_ceiling = None;
        plan.relations
            .get_mut(&other)
            .unwrap()
            .policies
            .authorized_writers = Some(POLICY);
        assert!(!admits(&plan));
    }
}

#[test]
fn a_write_to_a_named_relation_checks_its_own_destination() {
    let mut plan = fixture();
    asks_for_evidence(&mut plan);
    let other = RelationId(1);
    plan.relations
        .insert(other, plan.relations[&RELATION].clone());
    plan.relations
        .get_mut(&other)
        .unwrap()
        .policies
        .authorized_writers = Some(POLICY);
    let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
    effects.writes.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    assert!(admits(&plan));
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .write_ceiling = Some(POLICY);
    assert!(!admits(&plan));
    let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
    effects.writes.clear();
    effects.creates.insert(RELATION);
    assert!(!admits(&plan));
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .write_ceiling = None;
    assert!(admits(&plan));
    plan.handlers
        .get_mut(&HANDLE)
        .unwrap()
        .effects
        .removes
        .insert(other);
    assert!(!admits(&plan));
}

#[test]
fn missing_bindings_and_non_row_inputs_cannot_supply_a_write() {
    let mut plan = fixture();
    assert!(!predictable(&plan, HandlerId(2), |_| true));
    plan.handlers
        .get_mut(&HANDLE)
        .unwrap()
        .effects
        .writes_through_parameters
        .insert(FIELD_PARAM, [FIELD].into());
    let input = InputId(1);
    plan.inputs.get_mut(&input).unwrap().ty = INT;
    assert!(!admits(&plan));
    plan.inputs.get_mut(&input).unwrap().ty = WRITABLE;
    plan.types[WRITABLE.0 as usize] = TypeDef::Reference {
        kind: RefKind::Collection { row_type: ROW },
    };
    assert!(!admits(&plan));
    plan.handlers
        .get_mut(&HANDLE)
        .unwrap()
        .state
        .remove(&FIELD_PARAM);
    assert!(!admits(&plan));
    let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
    effects.writes_through_parameters.clear();
    effects.creates.insert(RelationId(8));
    assert!(!admits(&plan));
}

#[test]
fn prediction_charges_the_entire_walk_including_helpers_and_writable_inputs() {
    let mut plan = fixture();
    let effects = &mut plan.handlers.get_mut(&HANDLE).unwrap().effects;
    effects
        .writes_through_parameters
        .insert(REF_PARAM, [FIELD].into());
    effects.creates.insert(RELATION);
    effects.writes.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    effects.context.insert(ContextValue::Principal);
    plan.functions[0].calls.insert(FunctionId(2));
    plan.functions[2].body.instructions.push(instruction(
        Some(BOOL),
        Operation::RowExists { row: ValueId(0) },
    ));
    let mut total = 0;
    assert!(predictable(&plan, HANDLE, |cost| {
        total += cost;
        true
    }));
    // The handler and its inputs cost three, the writes and creation six,
    // and both functions with the call and point read four.
    assert_eq!(total, 13);
    for budget in 0..total {
        let mut used = 0;
        assert!(
            !predictable(&plan, HANDLE, |cost| {
                used += cost;
                used <= budget
            }),
            "budget {budget} of {total}"
        );
    }
    plan.functions[2]
        .body
        .instructions
        .push(instruction(None, Operation::RowScan { relation: RELATION }));
    assert!(admits(&plan));
    plan.functions[2].body.instructions.push(instruction(
        None,
        Operation::RowSeek {
            relation: RELATION,
            index: SearchIndexId(0),
            values: vec![],
            first: false,
        },
    ));
    assert!(admits(&plan));
    for (scope, held) in [
        (Scope::PerUser, true),
        (Scope::PerSession, false),
        (Scope::PerSpace, true),
    ] {
        plan.relations.get_mut(&RELATION).unwrap().scope = scope;
        assert_eq!(admits(&plan), held, "{scope:?}");
    }
    plan.functions[2].body.instructions.clear();
    plan.functions[2].calls.insert(FunctionId(3));
    assert!(!admits(&plan));
}

#[test]
fn a_point_read_a_lookup_and_a_scan_need_different_inputs() {
    let plan = presence_fixture();
    let needs = |op| {
        let mut needs = Needs::default();
        needs.add(&plan, &op);
        needs
    };
    let query = |query| Operation::Query {
        query,
        arguments: vec![],
        cardinality: Cardinality::Many,
    };
    assert_eq!(needs(query(PRESENT)), Needs::default());
    assert!(needs(query(QUERY)).whole_list);
    assert!(needs(query(QueryId(99))).whole_list);
    assert!(needs(Operation::RowScan { relation: RELATION }).whole_list);
    assert!(
        needs(Operation::OutputRead {
            output: ValueId(0),
            cardinality: Cardinality::Many
        })
        .server
    );
    assert!(
        needs(Operation::RowSeek {
            relation: RELATION,
            index: SearchIndexId(0),
            values: vec![],
            first: false
        })
        .lookup
    );
    assert_eq!(
        needs(Operation::RowExists { row: ValueId(0) }),
        Needs {
            row: true,
            ..Needs::default()
        }
    );
}

#[test]
fn another_space_and_a_server_operation_cannot_run_as_local_helpers() {
    let viewer = ValueId(0);
    let reference = ValueId(1);
    let library = |op, arguments| Operation::Library {
        op,
        arguments,
        regex: None,
    };
    let member = LibraryOpId::member(LibraryOpId::MEMBER_VALUE, ROW, ExportFieldId(0)).unwrap();
    for (operation, elsewhere, server) in [
        (library(LibraryOpId::SPACE_MEMBERS, vec![]), false, false),
        (
            library(LibraryOpId::SPACE_MEMBERS, vec![reference]),
            true,
            false,
        ),
        (
            library(LibraryOpId::VIEWER_MEMBERS, vec![viewer]),
            false,
            false,
        ),
        (
            library(LibraryOpId::VIEWER_MEMBERS, vec![viewer, reference]),
            true,
            false,
        ),
        (library(member, vec![reference]), true, false),
        (
            library(
                LibraryOpId(BootstrapLibraryOp::HtmlToMarkdown as u32),
                vec![reference],
            ),
            false,
            true,
        ),
        (
            Operation::MyRole {
                viewer,
                reference: Some(reference),
            },
            true,
            false,
        ),
    ] {
        let mut plan = fixture();
        let mut needs = Needs::default();
        needs.add(&plan, &operation);
        assert_eq!((needs.elsewhere, needs.server), (elsewhere, server));
        plan.functions[0].calls.insert(FunctionId(2));
        plan.functions[2]
            .body
            .instructions
            .push(instruction(None, operation));
        assert_eq!(admits(&plan), !(elsewhere || server));
    }
}

#[test]
fn a_field_of_another_instance_is_no_view_or_query_of_it() {
    let mut plan = fixture();
    plan.types[1] = TypeDef::Reference {
        kind: RefKind::Instance {
            interface: InterfaceId(7),
        },
    };
    let field = ExportFieldId(3);
    for (kind, members) in [
        (LibraryOpId::MEMBER_VALUE, true),
        (LibraryOpId::MEMBER_UNAVAILABLE, true),
        (LibraryOpId::MEMBER_SYNCING, true),
        (LibraryOpId::MEMBER_VIEW, false),
    ] {
        let op = LibraryOpId::member(kind, TypeId(1), field).unwrap();
        let mut needs = Needs::default();
        let operation = Operation::Library {
            op,
            arguments: vec![ValueId(0)],
            regex: None,
        };
        needs.add(&plan, &operation);
        assert_eq!((needs.members, needs.elsewhere), (members, !members));
        let found = members.then_some((InterfaceId(7), field));
        assert_eq!(crate::prediction::member_field(&plan, op), found);
        let mut plan = plan.clone();
        plan.functions[0].calls.insert(FunctionId(2));
        let body = &mut plan.functions[2].body;
        body.instructions.push(instruction(None, operation));
        assert_eq!(admits(&plan), members);
    }
}

#[test]
fn only_the_principal_and_event_time_are_available_for_prediction() {
    let mut plan = fixture();
    for (value, allowed) in [
        (ContextValue::Time, true),
        (ContextValue::Principal, true),
        (ContextValue::Random, false),
        (ContextValue::SessionKey, false),
        (ContextValue::Owner, false),
    ] {
        plan.handlers.get_mut(&HANDLE).unwrap().effects.context = [value.clone()].into();
        assert_eq!(admits(&plan), allowed, "{value:?}");
    }
}
