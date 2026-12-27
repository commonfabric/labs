//! The declarations a base plan adds to a generated one.

use std::collections::BTreeSet;

use commonfabric_core_ir::{identity::SiteId, plan::*};
use commonfabric_core_verify::sorted_window_key;

use crate::schema::{CLAIM, COUNT, DONE, ITEMS, NOTE, RECEIVE, SCAN, Schema, Types, push_function};

/// The first rows of `SCAN` in the order of an index.
pub const PAGE: QueryId = QueryId(4);

pub const SCREEN: ViewId = ViewId(0);
/// The view of the rows that `FRAME` lists.
pub const ROWS: ViewId = ViewId(1);
/// The template of `SCREEN`, which holds each kind of node and event.
pub const FRAME: TemplateId = TemplateId(0);
pub const ROW: TemplateId = TemplateId(1);
/// The arm of the region in `FRAME`.
pub const ARM: TemplateId = TemplateId(2);

/// The holes of `FRAME`.
pub const TEXT_HOLE: HoleId = HoleId(0);
pub const SELECTOR: HoleId = HoleId(1);

/// The handler of an ordinary control. It sends an event.
pub const PRESS: HandlerId = HandlerId(2);
/// The handler of a reviewed control.
pub const CONFIRM: HandlerId = HandlerId(3);
/// The handler of `RULE`. It creates a row.
pub const COPY: HandlerId = HandlerId(4);
pub const RULE: RuleId = RuleId(0);

/// Restricts reads to one user.
pub const PRIVATE: PolicyId = PolicyId(1);
/// Asserts integrity evidence.
pub const CERTIFIED: PolicyId = PolicyId(2);
/// Admits writes by `CONFIRM` through its reviewed control.
pub const REVIEWED: PolicyId = PolicyId(3);

/// Adds the declarations to a verified plan, which still verifies.
pub fn declare(schema: &mut Schema) {
    let types = schema.types;
    let plan = &mut schema.plan;
    policies(plan);
    handlers(plan, &types);
    let count = constant(plan, types.int, Literal::Int { value: 3 });
    views(plan, types.item, count);
    templates(plan, &types, count);
    plan.constants.push(Constant::Regex {
        source: "a+".into(),
        global: true,
        ignore_case: false,
        multiline: false,
        dot_all: false,
        unicode: true,
    });
}

fn constant(plan: &mut ExecutablePlan, ty: TypeId, value: Literal) -> ConstantId {
    plan.constants.push(Constant::Value { ty, value });
    ConstantId(plan.constants.len() as u32 - 1)
}

fn atom(kind: u32, parameters: Vec<AtomParameter>) -> PolicyAtom {
    PolicyAtom {
        kind,
        parameters,
        guards: PlanTable::new(),
        evidence: PlanTable::new(),
    }
}

fn clause(atom: PolicyAtom) -> Confidentiality {
    Confidentiality {
        clauses: [PolicyClause {
            alternatives: [atom].into(),
        }]
        .into(),
    }
}

fn policies(plan: &mut ExecutablePlan) {
    let text = |value: &str| AtomParameter::Text {
        value: value.into(),
    };
    let public = plan.policies[&CLAIM].clone();
    let mut private = public.clone();
    private.confidentiality = clause(atom(
        atom_kind::USER,
        vec![AtomParameter::Principal {
            value: "did:key:owner".into(),
        }],
    ));
    let mut certified = public.clone();
    certified.integrity = IntegrityExpr::Atom {
        atom: atom(atom_kind::POLICY_CERTIFIED, vec![text("Rendered")]),
    };
    let mut reviewed = public;
    reviewed.authorized_writers = Some(clause(atom(
        atom_kind::REVIEWED_HANDLER,
        vec![
            AtomParameter::Int {
                value: i64::from(CONFIRM.0),
            },
            text("Save"),
            text("Surface"),
            AtomParameter::Tuple {
                values: vec![AtomParameter::certified(text("Rendered"))],
            },
        ],
    )));
    plan.policies.extend([
        (PRIVATE, private),
        (CERTIFIED, certified),
        (REVIEWED, reviewed),
    ]);
    plan.interface.reviewed_writers.insert(CONFIRM);
}

fn handlers(plan: &mut ExecutablePlan, types: &Types) {
    let mut add = |id, argument, bound, instruction: Option<Instruction>, effects| {
        let body = Block {
            parameters: vec![argument],
            result: None,
            instructions: instruction.into_iter().collect(),
            exit: Exit::Return { value: None },
        };
        let effects: EffectSummary = effects;
        let function = push_function(
            plan,
            FunctionKind::Handler,
            types.unit,
            vec![],
            body,
            effects.clone(),
            BTreeSet::new(),
        );
        plan.handlers.insert(
            id,
            HandlerDef {
                function,
                argument_row_type: argument,
                result: types.unit,
                state: PlanTable::new(),
                exported_verb: None,
                bound,
                effects,
            },
        );
        function
    };
    add(
        PRESS,
        types.message,
        true,
        Some(Instruction {
            result: None,
            operation: Operation::Send {
                handler: RECEIVE,
                event: ValueId(0),
            },
        }),
        EffectSummary {
            sends: [EventTarget::Handler { handler: RECEIVE }].into(),
            ..Default::default()
        },
    );
    add(CONFIRM, types.message, true, None, EffectSummary::default());
    let copy = add(
        COPY,
        types.item,
        false,
        Some(Instruction {
            result: Some(types.item_ref),
            operation: Operation::RowCreate {
                relation: ITEMS,
                site: SiteId([20; 32]),
                record: ValueId(0),
            },
        }),
        EffectSummary {
            creates: [ITEMS].into(),
            ..Default::default()
        },
    );
    plan.rules.insert(
        RULE,
        RuleDef {
            query: SCAN,
            trigger: RuleTrigger::Change,
            handler: COPY,
            principal: RulePrincipal::InstalledBy,
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: 1000,
                effects: 1,
                interval_seconds: 1,
            },
        },
    );
    let site = InstructionSite {
        function: copy,
        block_path: vec![],
        instruction: 0,
    };
    let public = LabelExpr::Declared { policy: CLAIM };
    plan.labels.extend([
        (
            LabelTarget::SinkValue { site: site.clone() },
            public.clone(),
        ),
        (LabelTarget::SinkDestination { site: site.clone() }, public),
        (
            LabelTarget::SinkBranch { site },
            LabelExpr::Declared { policy: PRIVATE },
        ),
    ]);
    let items = plan.relations.get_mut(&ITEMS).expect("the items relation");
    items.policies.write_ceiling = Some(PRIVATE);
}

fn window(count: ConstantId) -> Window {
    Window {
        order: sorted_window_key(COUNT, Direction::Ascending),
        anchor: WindowAnchor::Start,
        direction: Direction::Ascending,
        offset: None,
        count: QueryArgument::Constant { id: count },
    }
}

fn views(plan: &mut ExecutablePlan, item: TypeId, count: ConstantId) {
    let mut page = plan.queries[&SCAN].clone();
    page.nodes.push(QueryNode {
        row_type: item,
        operator: Operator::Window {
            from: page.output.clone(),
            spec: window(count),
        },
    });
    page.output.node = NodeId(1);
    page.identity = ElementIdentity::Input { from: NodeId(0) };
    page.evaluation = Evaluation::Incremental;
    let inputs = page.inputs.clone();
    plan.queries.insert(PAGE, page);
    for (id, query, template) in [(SCREEN, SCAN, FRAME), (ROWS, PAGE, ROW)] {
        plan.views.insert(
            id,
            ViewDef {
                query,
                row_type: item,
                demand: Demand::Maintained,
                inputs: inputs.clone(),
                kept: None,
                template: Some(template),
                label: LabelExpr::Dynamic,
            },
        );
    }
    plan.interface.outputs.insert(
        SCREEN,
        ExportOutput {
            name: ExportName {
                current: "screen".into(),
                former: BTreeSet::new(),
            },
            row_type: item,
            fields: PlanTable::new(),
            label: LabelExpr::Dynamic,
        },
    );
}

fn templates(plan: &mut ExecutablePlan, types: &Types, count: ConstantId) {
    let hole = |field, ty| Hole {
        field,
        ty,
        sink: SinkClass::Text,
    };
    let text = |value: &str| TemplateNode::Text {
        value: value.into(),
    };
    let press = button(
        EventBinding {
            target: EventBindingTarget::Handler { handler: PRESS },
            argument_row_type: types.message,
            arguments: [
                (FieldId(0), EventArgument::Column { field: COUNT }),
                (FieldId(1), EventArgument::Column { field: NOTE }),
            ]
            .into(),
            lookups: vec![],
            session_reads: PlanKeys::new(),
            prediction: Prediction::ConfirmedOnly,
        },
        PlanTable::new(),
    );
    let attributes = [
        ("data-ui-action", "Save"),
        ("data-ui-pattern", "Surface"),
        ("data-ui-event-integrity", "Rendered"),
    ]
    .map(|(name, value)| {
        let value = Literal::String {
            value: value.into(),
        };
        let value = constant(plan, types.text, value);
        (name.into(), Attribute::Constant { value })
    });
    let confirm = button(
        EventBinding {
            target: EventBindingTarget::Reviewed {
                handler: CONFIRM,
                node: 0,
                discloses: [TEXT_HOLE].into(),
            },
            argument_row_type: types.message,
            arguments: [(FieldId(0), EventArgument::Column { field: COUNT })].into(),
            lookups: vec![],
            session_reads: PlanKeys::new(),
            prediction: Prediction::ConfirmedOnly,
        },
        attributes.into(),
    );
    let frame = TemplateDef {
        view: SCREEN,
        root: TemplateNode::Fragment {
            children: vec![
                TemplateNode::Hole { hole: TEXT_HOLE },
                press,
                confirm,
                TemplateNode::Region {
                    selector: SELECTOR,
                    arms: [(1, ARM)].into(),
                    default: Some(ARM),
                },
                TemplateNode::List {
                    view: ROWS,
                    window: window(count),
                    item: ROW,
                    key: ElementIdentity::Input { from: NodeId(0) },
                },
            ],
        },
        holes: [
            (TEXT_HOLE, hole(COUNT, types.int)),
            (SELECTOR, hole(DONE, types.bool)),
        ]
        .into(),
    };
    let plain = |view, value| TemplateDef {
        view,
        root: text(value),
        holes: PlanTable::new(),
    };
    plan.templates = [
        (FRAME, frame),
        (ROW, plain(ROWS, "row")),
        (ARM, plain(SCREEN, "done")),
    ]
    .into();
}

fn button(event: EventBinding, attributes: PlanTable<Text, Attribute>) -> TemplateNode {
    TemplateNode::Element {
        tag: "button".into(),
        attributes,
        children: vec![],
        events: [("click".into(), event)].into(),
    }
}
