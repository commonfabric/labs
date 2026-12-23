//! Which handlers certainly leave a session field at its default.

use super::*;

const EVENT: TypeId = TypeId(0);
const DRAFT: TypeId = TypeId(1);
const REPLY: TypeId = TypeId(2);
const COUNT: TypeId = TypeId(3);
const TEXT: TypeId = TypeId(4);
const SESSION: TypeId = TypeId(5);
const SHARED: TypeId = TypeId(6);
const EMPTY: ConstantId = ConstantId(4);

/// A session relation with a draft and a reply, and a stored one with a count.
/// The empty text is the default of each field.
fn plan() -> ExecutablePlan {
    let mut plan = empty_plan().executable;
    let row = || TypeDef::Row {
        fields: PlanTable::new(),
    };
    let writable = |row_type, field| TypeDef::Reference {
        kind: RefKind::Writable {
            row_type,
            field: FieldId(field),
        },
    };
    plan.types = vec![
        row(),
        writable(SESSION, 1),
        writable(SESSION, 2),
        writable(SHARED, 1),
        TypeDef::String,
        row(),
        row(),
    ];
    for (id, row_type, scope) in [
        (1, SESSION, Scope::PerSession),
        (2, SHARED, Scope::PerSpace),
    ] {
        let field = FieldDef {
            ty: typed(TEXT.0),
            nested_path: None,
            storage: StorageClass::Packed,
            default: Some(EMPTY),
            floor: None,
            write_ceiling: None,
        };
        plan.relations.insert(
            RelationId(id),
            RelationDef {
                row_type,
                kind: RowKind::Record,
                scope,
                fields: [(FieldId(1), field.clone()), (FieldId(2), field)].into(),
                owner_column: None,
                policies: RelationPolicies::default(),
                allow_skip: false,
                indexes: PlanTable::new(),
                source: RelationSource::Stored,
            },
        );
    }
    plan
}

fn block(parameters: &[TypeId], instructions: Vec<Instruction>, exit: Exit) -> Block {
    Block {
        parameters: parameters.to_vec(),
        instructions,
        result: None,
        exit,
    }
}

fn change(operation: Operation) -> Instruction {
    Instruction {
        operation,
        result: None,
    }
}

fn constant(id: u32) -> Instruction {
    Instruction {
        operation: Operation::Constant {
            constant: ConstantId(id),
        },
        result: Some(TEXT),
    }
}

fn set(reference: u32, value: u32) -> Instruction {
    change(Operation::FieldSet {
        reference: ValueId(reference),
        value: ValueId(value),
    })
}

fn arm(exit: Exit) -> Box<Arm> {
    Box::new(Arm {
        arguments: vec![],
        body: block(&[], vec![], exit),
    })
}

fn returned() -> Exit {
    Exit::Return { value: None }
}

fn yielded() -> Exit {
    Exit::Yield { value: None }
}

#[test]
fn a_reset_counts_when_nothing_after_it_can_change_the_session() {
    let plan = plan();
    // The parameters are the event, the draft, the reply and the count. Value 4
    // is the literal.
    let proved = |literal, rest: Vec<Instruction>| {
        let mut body = vec![constant(literal), set(1, 4)];
        body.extend(rest);
        let body = block(&[EVENT, DRAFT, REPLY, COUNT], body, returned());
        plan.session_reset(&body, &|_| None)
    };
    let create = |relation| Instruction {
        operation: Operation::RowCreate {
            relation: RelationId(relation),
            site: SITE,
            record: ValueId(4),
        },
        result: Some(TEXT),
    };
    let draft = Some(ParameterId(1));
    assert_eq!(proved(EMPTY.0, vec![]), draft);
    assert_eq!(proved(EMPTY.0, vec![set(3, 4), create(2)]), draft);
    assert_eq!(proved(EMPTY.0 + 1, vec![]), None, "another literal");
    assert_eq!(proved(EMPTY.0, vec![create(1)]), None, "a session row");
    assert_eq!(proved(EMPTY.0, vec![set(0, 4)]), None, "an unknown field");
    assert_eq!(
        proved(EMPTY.0, vec![set(4, 4)]),
        None,
        "a computed reference"
    );
    let call = change(Operation::Call {
        function: FunctionId(0),
        arguments: vec![],
    });
    assert_eq!(proved(EMPTY.0, vec![call]), None, "a call");
    // The last of two assignments decides.
    let twice = vec![constant(EMPTY.0 + 1), set(1, 5)];
    assert_eq!(proved(EMPTY.0, twice), None, "a later literal");
    assert_eq!(proved(EMPTY.0, vec![set(2, 4)]), Some(ParameterId(2)));
}

#[test]
fn an_earlier_return_hides_a_reset() {
    let plan = plan();
    let proved = |before: Operation| {
        let body = vec![change(before), constant(EMPTY.0), set(1, 2)];
        let body = block(&[EVENT, DRAFT], body, returned());
        plan.session_reset(&body, &|_| None).is_some()
    };
    for (exit, expected) in [(yielded(), true), (returned(), false)] {
        assert_eq!(
            proved(Operation::Block {
                arm: arm(exit.clone())
            }),
            expected
        );
        assert_eq!(
            proved(Operation::If {
                condition: ValueId(0),
                yes: arm(yielded()),
                no: arm(exit.clone()),
            }),
            expected
        );
        assert_eq!(
            proved(Operation::Switch {
                value: ValueId(0),
                arms: Default::default(),
                default: Some(arm(exit.clone())),
            }),
            expected
        );
        assert_eq!(
            proved(Operation::Loop {
                initial: vec![],
                body: Box::new(block(&[], vec![], exit)),
            }),
            expected
        );
    }
}

/// CLIENT-50 rules out a prediction from unseen state. Only the arguments of
/// the event can prove which of two drafts a commit clears.
#[test]
fn a_known_event_boolean_shows_which_draft_is_reset() {
    let plan = plan();
    let argument = |field| Instruction {
        operation: Operation::RowGet {
            row: ValueId(0),
            field: FieldId(field),
        },
        result: Some(EVENT),
    };
    let reset = |reference| {
        Box::new(Arm {
            arguments: vec![ValueId(reference)],
            body: block(&[DRAFT], vec![constant(EMPTY.0), set(0, 1)], yielded()),
        })
    };
    let body = block(
        &[EVENT, DRAFT, REPLY],
        vec![
            argument(0),
            change(Operation::If {
                condition: ValueId(3),
                yes: arm(returned()),
                no: arm(yielded()),
            }),
            argument(1),
            change(Operation::If {
                condition: ValueId(4),
                yes: reset(2),
                no: reset(1),
            }),
        ],
        returned(),
    );
    let run = |erase: Option<bool>, thread: Option<bool>| {
        plan.session_reset(&body, &|field| [erase, thread][field.0 as usize])
    };
    assert_eq!(run(Some(false), Some(false)), Some(ParameterId(1)));
    assert_eq!(run(Some(false), Some(true)), Some(ParameterId(2)));
    assert_eq!(run(Some(true), Some(true)), None);
    assert_eq!(run(None, Some(false)), None);
    assert_eq!(run(Some(false), None), None);
}
