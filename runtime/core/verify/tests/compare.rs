//! Lists the differences between two plans of one bundle, by kind.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use Kind::*;
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE,
    upgrade::{
        LockScope, LockSnapshot,
        compare::{Difference, Kind, Linked, differences, identifiers, loosened},
    },
};

const LINEAGE: LineageId = LineageId([1; 32]);
const RELATION: RelationId = RelationId(1);
const FIELD: FieldId = FieldId(2);
const POLICY: PolicyId = PolicyId(3);
const INPUT: InputId = InputId(4);
const HANDLER: HandlerId = HandlerId(5);
const VERB: VerbId = VerbId(6);
const VIEW: ViewId = ViewId(7);
const QUERY: QueryId = QueryId(8);
const REQUEST: EffectId = EffectId(9);
const RULE: RuleId = RuleId(10);
const TEMPLATE: TemplateId = TemplateId(11);
const OTHER: PolicyId = PolicyId(12);

const INT: TypeId = TypeId(0);
const TEXT: TypeId = TypeId(1);
const ROW: TypeId = TypeId(2);
const SIGNATURE: TypeId = TypeId(3);

fn typed(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn atom(user: &str) -> PolicyAtom {
    PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal { value: user.into() }],
        guards: Default::default(),
        evidence: Default::default(),
    }
}

/// A policy with one clause that any of `readers` satisfies.
fn readers(readers: &[&str]) -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: [PolicyClause {
                alternatives: readers.iter().map(|user| atom(user)).collect(),
            }]
            .into(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn evidence(user: &str) -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        integrity: IntegrityExpr::Atom { atom: atom(user) },
        ..readers(&[])
    }
}

fn name(text: &str) -> ExportName {
    ExportName {
        current: text.into(),
        former: Default::default(),
    }
}

fn work() -> WorkCounts {
    WorkCounts {
        rows_returned: false,
        changes_since_read: false,
        relations_scanned: Default::default(),
        reference_hops: 0,
        other_spaces: 0,
        first_result_round_trips: 1,
    }
}

fn function() -> Function {
    Function {
        signature: SIGNATURE,
        kind: FunctionKind::Pure,
        locals: vec![],
        body: Block {
            parameters: vec![],
            result: None,
            instructions: vec![],
            exit: Exit::Return { value: None },
        },
        effects: Default::default(),
        calls: Default::default(),
        result_label: LabelExpr::Dynamic,
    }
}

/// A plan with one declaration of each kind that a comparison looks at.
fn plan() -> ExecutablePlan {
    let event = EventBinding {
        target: EventBindingTarget::Handler { handler: HANDLER },
        argument_row_type: ROW,
        arguments: Default::default(),
        lookups: vec![],
        session_reads: Default::default(),
        prediction: Prediction::ConfirmedOnly,
    };
    let through = |field| [(ParameterId(0), [field].into())].into();
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::String,
            TypeDef::Row {
                fields: [(FIELD, typed(INT))].into(),
            },
            TypeDef::Signature {
                parameters: vec![],
                result: TEXT,
            },
        ],
        relations: [(
            RELATION,
            RelationDef {
                row_type: ROW,
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields: [(
                    FIELD,
                    FieldDef {
                        ty: typed(INT),
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: Some(ConstantId(0)),
                        floor: Some(POLICY),
                        write_ceiling: None,
                    },
                )]
                .into(),
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: Default::default(),
                source: RelationSource::Stored,
            },
        )]
        .into(),
        inputs: [(
            INPUT,
            InputDef {
                ty: INT,
                kind: InputKind::Value,
                default: None,
                requires_integrity: None,
                wish: None,
                scope: None,
            },
        )]
        .into(),
        queries: [(
            QUERY,
            QueryDef {
                parameters: vec![],
                nodes: vec![QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: RELATION },
                }],
                output: QueryEdge {
                    node: NodeId(0),
                    row_type: ROW,
                },
                viewer_dependent: false,
                inputs: [ViewInput::Relation { relation: RELATION }].into(),
                identity: ElementIdentity::Untraced,
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        )]
        .into(),
        views: [(
            VIEW,
            ViewDef {
                query: QUERY,
                row_type: ROW,
                demand: Demand::Maintained,
                inputs: Default::default(),
                kept: None,
                template: Some(TEMPLATE),
                label: LabelExpr::Declared { policy: POLICY },
            },
        )]
        .into(),
        constants: vec![Constant::Value {
            ty: INT,
            value: Literal::Int { value: 1 },
        }],
        functions: vec![function()],
        handlers: [(
            HANDLER,
            HandlerDef {
                function: FunctionId(0),
                argument_row_type: ROW,
                result: INT,
                state: [(ParameterId(0), INPUT)].into(),
                exported_verb: Some(VERB),
                bound: true,
                effects: EffectSummary {
                    writes_through_parameters: through(FIELD),
                    reads: ReadSummary {
                        through_parameters: through(FIELD),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
        )]
        .into(),
        rules: [(
            RULE,
            RuleDef {
                query: QUERY,
                trigger: RuleTrigger::Change,
                handler: HANDLER,
                principal: RulePrincipal::InstalledBy,
                mode: RuleMode::LatestState,
                budget: RuleBudget {
                    fuel: 1,
                    effects: 1,
                    interval_seconds: 1,
                },
            },
        )]
        .into(),
        effects: [(
            REQUEST,
            EffectDef {
                sink: "https".into(),
                request: FunctionId(0),
                response: ROW,
                repeatable: false,
                receiver: HANDLER,
                request_label: LabelExpr::Dynamic,
            },
        )]
        .into(),
        templates: [(
            TEMPLATE,
            TemplateDef {
                view: VIEW,
                root: TemplateNode::Element {
                    tag: "button".into(),
                    attributes: Default::default(),
                    children: vec![],
                    events: [("click".into(), event)].into(),
                },
                holes: [(
                    HoleId(0),
                    Hole {
                        field: FIELD,
                        ty: TEXT,
                        sink: SinkClass::Text,
                    },
                )]
                .into(),
            },
        )]
        .into(),
        sub_plans: Default::default(),
        policies: [(POLICY, readers(&["ada", "bo"])), (OTHER, evidence("cy"))].into(),
        labels: Default::default(),
        interface: InterfaceDef {
            outputs: [(
                VIEW,
                ExportOutput {
                    name: name("shelf"),
                    row_type: ROW,
                    fields: [(
                        ExportFieldId(2),
                        ExportField {
                            name: name("count"),
                            field: FIELD,
                            ty: typed(INT),
                        },
                    )]
                    .into(),
                    label: LabelExpr::Dynamic,
                },
            )]
            .into(),
            verbs: [(
                VERB,
                ExportVerb {
                    name: name("taste"),
                    handler: HANDLER,
                    argument_row_type: ROW,
                    result: INT,
                    effects: Default::default(),
                    caller_requirements: Some(OTHER),
                    work: work(),
                },
            )]
            .into(),
            reviewed_writers: [HANDLER].into_iter().collect(),
            ..Default::default()
        },
    }
}

type Found = Vec<(Kind, &'static str, Option<u32>)>;

/// Lists the differences between two plans, without the parts that differ only
/// in their bytes.
fn between(old: &ExecutablePlan, new: &ExecutablePlan) -> Found {
    let found = differences(old, new).into_iter();
    found
        .filter(|d| d.kind != Code)
        .map(|d| (d.kind, d.part, d.at))
        .collect()
}

/// Lists the differences that `change` makes.
fn changed(change: impl FnOnce(&mut ExecutablePlan)) -> Found {
    let (old, mut new) = (plan(), plan());
    change(&mut new);
    assert!(!differences(&old, &new).is_empty());
    between(&old, &new)
}

/// Asserts that a change is listed, and that undoing it is listed the other way.
fn relaxes(
    [relaxed, tightened]: [Kind; 2],
    part: &'static str,
    at: impl Into<Option<u32>>,
    change: impl FnOnce(&mut ExecutablePlan),
) {
    let (old, mut new) = (plan(), plan());
    change(&mut new);
    let at = at.into();
    assert!(between(&old, &new).contains(&(relaxed, part, at)), "{part}");
    assert!(
        !between(&old, &new).contains(&(tightened, part, at)),
        "{part}"
    );
    assert!(
        between(&new, &old).contains(&(tightened, part, at)),
        "{part}"
    );
    assert!(
        !between(&new, &old).contains(&(relaxed, part, at)),
        "{part}"
    );
}

const READERS: [Kind; 2] = [ConfidentialityRelaxed, ConfidentialityTightened];
const EVIDENCE: [Kind; 2] = [IntegrityRelaxed, IntegrityTightened];
const MORE_EVIDENCE: [Kind; 2] = [IntegrityTightened, IntegrityRelaxed];

fn field(plan: &mut ExecutablePlan) -> &mut FieldDef {
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.fields.get_mut(&FIELD).unwrap()
}

fn handler(plan: &mut ExecutablePlan) -> &mut HandlerDef {
    plan.handlers.get_mut(&HANDLER).unwrap()
}

fn verb(plan: &mut ExecutablePlan) -> &mut ExportVerb {
    plan.interface.verbs.get_mut(&VERB).unwrap()
}

fn request(plan: &mut ExecutablePlan) -> &mut EffectDef {
    plan.effects.get_mut(&REQUEST).unwrap()
}

fn relation(plan: &mut ExecutablePlan) -> &mut RelationDef {
    plan.relations.get_mut(&RELATION).unwrap()
}

fn query(plan: &mut ExecutablePlan) -> &mut QueryDef {
    plan.queries.get_mut(&QUERY).unwrap()
}

/// Adds an operation to the only function.
fn operation(plan: &mut ExecutablePlan, operation: Operation) {
    let result = None;
    let instruction = Instruction { result, operation };
    plan.functions[0].body.instructions.push(instruction);
}

fn template(plan: &mut ExecutablePlan) -> &mut TemplateDef {
    plan.templates.get_mut(&TEMPLATE).unwrap()
}

#[test]
fn positions_of_types_constants_and_functions_are_no_difference() {
    assert!(differences(&plan(), &plan()).is_empty());
    // Every table that is numbered by position gets a new first entry.
    let renumber = |plan: &mut ExecutablePlan| {
        let shift = |ty: &mut TypeId| ty.0 += 1;
        plan.types.insert(0, TypeDef::Bool);
        for ty in &mut plan.types {
            match ty {
                TypeDef::Row { fields } => fields.values_mut().for_each(|f| shift(&mut f.ty)),
                TypeDef::Signature { result, .. } => shift(result),
                _ => {}
            }
        }
        plan.constants.insert(
            0,
            Constant::Value {
                ty: TypeId(0),
                value: Literal::Bool { value: true },
            },
        );
        let Constant::Value { ty, .. } = &mut plan.constants[1] else {
            unreachable!()
        };
        shift(ty);
        plan.functions.insert(0, function());
        plan.functions
            .iter_mut()
            .for_each(|f| shift(&mut f.signature));
        shift(&mut field(plan).ty.ty);
        field(plan).default = Some(ConstantId(1));
        shift(&mut plan.inputs.get_mut(&INPUT).unwrap().ty);
        handler(plan).function = FunctionId(1);
        shift(&mut handler(plan).argument_row_type);
        shift(&mut handler(plan).result);
        shift(&mut verb(plan).argument_row_type);
        shift(&mut verb(plan).result);
        request(plan).request = FunctionId(1);
        shift(&mut request(plan).response);
        let output = plan.interface.outputs.get_mut(&VIEW).unwrap();
        output.fields.values_mut().for_each(|f| shift(&mut f.ty.ty));

        // The page gets a new first hole, and a column for it.
        let page = template(plan);
        let hole = page.holes[&HoleId(0)].clone();
        page.holes = [
            (
                HoleId(0),
                Hole {
                    field: FieldId(0),
                    ..hole.clone()
                },
            ),
            (HoleId(1), hole),
        ]
        .into();
        let TemplateNode::Element { children, .. } = &mut page.root else {
            unreachable!()
        };
        let TemplateNode::Application { bindings, .. } = &mut children[0] else {
            unreachable!()
        };
        *bindings = [(INPUT, Binding::Column { field: FieldId(1) })].into();
        let shown = plan.interface.queries.get(&ExportQueryId(7)).unwrap();
        let shown = ExportQuery {
            row_type: TypeId(2),
            ..shown.clone()
        };
        plan.interface.queries = [(ExportQueryId(7), shown)].into_iter().collect();
        let moved = transformation(1, [9; 32]);
        plan.interface.transformations = [moved].into_iter().collect();
    };
    let with_page = || {
        let mut plan = plan();
        plan.sub_plans.insert(CHILD, child(Default::default()));
        let TemplateNode::Element { children, .. } = &mut template(&mut plan).root else {
            unreachable!()
        };
        children.push(TemplateNode::Application {
            sub_plan: CHILD,
            bindings: [(INPUT, Binding::Column { field: FieldId(0) })].into(),
        });
        let shown = ExportQuery {
            name: name("[UI]"),
            query: QUERY,
            parameters: vec![],
            row_type: ROW,
            work: work(),
        };
        plan.interface.queries = [(ExportQueryId(7), shown)].into_iter().collect();
        plan.interface.transformations = [transformation(0, [2; 32])].into_iter().collect();
        plan
    };
    let (old, mut new) = (with_page(), with_page());
    renumber(&mut new);
    let parts = differences(&old, &new).into_iter();
    let parts: Vec<_> = parts.map(|d| (d.kind, d.part)).collect();
    let page = [(Code, "functions"), (Code, "interface"), (Code, "page")];
    assert_eq!(parts, page);
}

#[test]
fn positions_in_an_event_and_the_order_of_captured_parameters_are_no_difference() {
    let click = |change: &dyn Fn(&mut EventBinding)| {
        let mut plan = plan();
        let TemplateNode::Element { events, .. } = &mut template(&mut plan).root else {
            unreachable!()
        };
        events.values_mut().for_each(change);
        plan
    };
    let event = |position: u32| {
        click(&|event| {
            let hole = || [HoleId(position)].into_iter().collect::<PlanKeys<_>>();
            let field = FieldId(position);
            event.target = EventBindingTarget::Reviewed {
                handler: HANDLER,
                node: position,
                discloses: hole(),
            };
            event.argument_row_type = TypeId(position);
            event.arguments = [(FIELD, EventArgument::Column { field })].into();
            event.lookups = vec![EventLookup {
                query: QUERY,
                parameters: [(ParameterId(position), EventArgument::Column { field })].into(),
            }];
            event.prediction = Prediction::Predict { holes: hole() };
        })
    };
    assert_eq!(between(&event(0), &event(1)), []);
    assert_ne!(event(0), event(1));

    // What the event does and what the person enters are no positions.
    let changed = [(Sends, "page event", Some(11))];
    let with = |argument: EventArgument| {
        click(&|event| event.arguments = [(FIELD, argument.clone())].into())
    };
    let field = FieldId(0);
    let entered = |name: &str| EventArgument::Payload { name: name.into() };
    let column = with(EventArgument::Column { field });
    assert_eq!(between(&column, &with(entered("value"))), changed);
    assert_eq!(
        between(&with(entered("value")), &with(entered("checked"))),
        changed
    );
    let confirmed = click(&|event| event.prediction = Prediction::SessionLocal);
    assert_eq!(between(&plan(), &confirmed), changed);

    let captured = |inputs: [u32; 2]| {
        let mut plan = plan();
        let parameters: Vec<_> = (0..)
            .map(ParameterId)
            .zip(inputs)
            .map(|(id, input)| Parameter {
                id,
                ty: INT,
                source: ParameterSource::Input {
                    input: InputId(input),
                },
            })
            .collect();
        query(&mut plan).parameters = parameters.clone();
        let shown = ExportQuery {
            name: name("rows"),
            query: QUERY,
            parameters,
            row_type: ROW,
            work: work(),
        };
        plan.interface.queries = [(ExportQueryId(7), shown)].into_iter().collect();
        plan
    };
    assert_eq!(between(&captured([4, 20]), &captured([20, 4])), []);
    assert_eq!(
        between(&captured([4, 20]), &captured([4, 21])),
        [
            (Interface, "exported query", Some(7)),
            (Reads, "query", Some(8))
        ]
    );
    // What a caller passes has an order.
    let passed = |types: [TypeId; 2]| {
        let mut plan = captured([0, 0]);
        let shown = plan.interface.queries.get(&ExportQueryId(7)).unwrap();
        let mut shown = shown.clone();
        for (parameter, ty) in shown.parameters.iter_mut().zip(types) {
            parameter.source = ParameterSource::Caller;
            parameter.ty = ty;
        }
        plan.interface.queries = [(ExportQueryId(7), shown)].into_iter().collect();
        plan
    };
    assert_eq!(
        between(&passed([INT, TEXT]), &passed([TEXT, INT])),
        [(Interface, "exported query", Some(7))]
    );
}

#[test]
fn a_reviewer_looks_first_at_what_weakens_a_protection_or_loses_data() {
    let urgent = [
        ConfidentialityRelaxed,
        IntegrityRelaxed,
        Writers,
        WritersRemoved,
        IdentifierRetired,
        Unpaired,
    ];
    let rest = [
        ConfidentialityTightened,
        IntegrityTightened,
        Sends,
        Stored,
        Interface,
        Reads,
        IdentifierAdded,
        Code,
    ];
    assert!(urgent.iter().all(|kind| kind.urgent()));
    assert!(!rest.iter().any(|kind| kind.urgent()));
}

/// An exported function that a policy names, at a position in the plan.
fn transformation(function: u32, binding: [u8; 32]) -> (FunctionId, Transformation) {
    let transformation = Transformation {
        module: [1; 32],
        symbol: "summary".into(),
        binding,
    };
    (FunctionId(function), transformation)
}

const CHILD: SubPlanUseId = SubPlanUseId(13);

fn child(bindings: PlanTable<InputId, Binding>) -> SubPlanUse {
    SubPlanUse {
        site: SiteId([0; 32]),
        target: SubPlanTarget::Plan {
            hash: PlanHash([1; 32]),
        },
        bindings,
        mode: SubPlanMode::Once,
    }
}

#[test]
fn a_part_that_is_not_compared_is_listed_beside_the_rest() {
    let parts = |change: &dyn Fn(&mut ExecutablePlan)| -> Vec<_> {
        let (old, mut new) = (plan(), plan());
        change(&mut new);
        let found = differences(&old, &new).into_iter();
        found.map(|d| (d.kind, d.part)).collect()
    };
    // Another value in the page, together with a stored field.
    let change = |plan: &mut ExecutablePlan| {
        template(plan).holes.get_mut(&HoleId(0)).unwrap().field = FieldId(20);
        field(plan).storage = StorageClass::Packed;
    };
    assert_eq!(parts(&change), [(Stored, "storage"), (Code, "page")]);
    let nodes = |plan: &mut ExecutablePlan| {
        let edge = query(plan).output.clone();
        let sources = vec![edge];
        query(plan).nodes.push(QueryNode {
            row_type: ROW,
            operator: Operator::Union { sources },
        });
    };
    assert_eq!(parts(&nodes), [(Code, "queries")]);
    assert_eq!(
        parts(&|plan| plan.header.language_version = 2),
        [(Code, "header")]
    );
    assert_eq!(
        parts(&|plan| operation(plan, Operation::Null)),
        [(Code, "functions")]
    );
    let unused = |plan: &mut ExecutablePlan| {
        plan.policies.insert(PolicyId(30), readers(&[]));
    };
    assert_eq!(parts(&unused), [(Code, "policies")]);
    let stated = |plan: &mut ExecutablePlan| {
        let function = FunctionId(0);
        let target = LabelTarget::FunctionResult { function };
        plan.labels.insert(target, LabelExpr::Dynamic);
    };
    assert_eq!(parts(&stated), [(Code, "labels")]);
    let costs = |plan: &mut ExecutablePlan| {
        let work = [(RELATION, work())];
        plan.interface.relation_work = work.into_iter().collect();
    };
    assert_eq!(parts(&costs), [(Code, "interface")]);
    let unread = |plan: &mut ExecutablePlan| plan.types.push(TypeDef::Bool);
    assert_eq!(parts(&unread), [(Code, "plan")]);
}

#[test]
fn a_child_with_a_new_hash_is_no_difference_of_its_parent() {
    let with_child = |hash| {
        let mut plan = plan();
        let mut child = child(Default::default());
        child.target = SubPlanTarget::Plan {
            hash: PlanHash([hash; 32]),
        };
        plan.sub_plans.insert(CHILD, child);
        plan
    };
    assert!(differences(&with_child(1), &with_child(2)).is_empty());
}

#[test]
fn an_embedded_pattern_that_receives_other_data_is_listed() {
    let with_two_handlers = || {
        let mut plan = plan();
        let handler = plan.handlers[&HANDLER].clone();
        plan.handlers.insert(HandlerId(20), handler);
        plan
    };
    // A use holds its bindings where it repeats for each row, and the page
    // holds them where the pattern is mounted once.
    let in_use = |binding: &Binding| {
        let mut plan = with_two_handlers();
        let bindings = [(INPUT, binding.clone())].into();
        plan.sub_plans.insert(CHILD, child(bindings));
        plan
    };
    let in_page = |binding: &Binding| {
        let mut plan = with_two_handlers();
        plan.sub_plans.insert(CHILD, child(Default::default()));
        template(&mut plan).root = TemplateNode::Application {
            sub_plan: CHILD,
            bindings: [(INPUT, binding.clone())].into(),
        };
        plan
    };
    let column = |field| Binding::Column { field };
    let verb = |handler, parameter| Binding::Verb {
        handler,
        state: [(ParameterId(parameter), column(FIELD))]
            .into_iter()
            .collect(),
    };
    let compute = |id| Binding::Compute {
        function: FunctionId(id),
    };
    let constant = |id| Binding::Constant {
        constant: ConstantId(id),
    };
    let given = |field, row| Binding::FieldRef { row, field };
    let input = Binding::Input { input: INPUT };
    for with in [&in_use as &dyn Fn(&Binding) -> ExecutablePlan, &in_page] {
        let kinds = |old: Binding, new: Binding| between(&with(&old), &with(&new));
        let moved = [(Reads, "embedded pattern", Some(13))];
        assert_eq!(kinds(column(FIELD), input.clone()), moved);
        assert_eq!(kinds(column(FIELD), compute(0)), moved);
        // What the child can write.
        let both = [
            (Writers, "embedded pattern", Some(13)),
            (Reads, "embedded pattern", Some(13)),
        ];
        assert_eq!(
            kinds(given(FIELD, FieldId(0)), given(FieldId(20), FieldId(0))),
            both
        );
        assert_eq!(kinds(verb(HANDLER, 0), verb(HandlerId(20), 0)), both);
        let state = [(ParameterId(0), input.clone())].into_iter().collect();
        let captures = Binding::Verb {
            handler: HANDLER,
            state,
        };
        assert_eq!(kinds(verb(HANDLER, 0), captures), moved);
        let collection = Binding::Collection { relation: RELATION };
        assert_eq!(kinds(input.clone(), collection), both);
        for kind in [
            RefKind::Writable {
                row_type: ROW,
                field: FIELD,
            },
            RefKind::Collection { row_type: ROW },
        ] {
            let [one, other] = [20, 21].map(|id| {
                let mut plan = with(&Binding::Input { input: InputId(id) });
                let ty = TypeId(plan.types.len() as u32);
                plan.types.push(TypeDef::Reference { kind: kind.clone() });
                for id in [20, 21] {
                    let mut input = plan.inputs[&INPUT].clone();
                    input.ty = ty;
                    plan.inputs.insert(InputId(id), input);
                }
                plan
            });
            assert_eq!(between(&one, &other), both);
        }
        // Positions.
        assert_eq!(kinds(verb(HANDLER, 0), verb(HANDLER, 1)), []);
        assert_eq!(kinds(column(FIELD), column(FieldId(20))), []);
        assert_eq!(
            kinds(given(FIELD, FieldId(0)), given(FIELD, FieldId(1))),
            []
        );
        assert_eq!(kinds(compute(0), compute(1)), []);
        assert_eq!(kinds(constant(0), constant(1)), []);
        // The columns are read by the functions of the page's query.
        assert!(!differences(&with(&column(FIELD)), &with(&column(FieldId(20)))).is_empty());
    }
    let found = between(&in_use(&column(FIELD)), &with_two_handlers());
    assert_eq!(found, [(Reads, "embedded pattern", Some(13))]);

    // The page can bind what the use bound before.
    let verb = verb(HANDLER, 0);
    let found = between(&in_use(&verb), &in_page(&verb));
    let writes = |kind: &Kind| matches!(kind, Writers | WritersRemoved);
    assert!(!found.iter().any(|(kind, ..)| writes(kind)), "{found:?}");
}

/// T-LIFE-32. What a compiler loosens counts in the plan that forbids it and in each
/// plan that this one links, also where the root did not change itself.
#[test]
fn a_plan_forbids_a_later_compile_to_loosen_it_and_what_it_links() {
    let hash = |n| PlanHash([n; 32]);
    let linking = |target, stated| {
        let mut plan = plan();
        let mut used = child(Default::default());
        used.target = SubPlanTarget::Plan { hash: target };
        plan.sub_plans.insert(CHILD, used);
        plan.interface.never_relax = stated;
        plan
    };
    // The later compile lets everybody read what the innermost plan restricted.
    let inner = |strict: bool| {
        let mut plan = plan();
        if !strict {
            plan.views.get_mut(&VIEW).unwrap().label = LabelExpr::Dynamic;
        }
        plan
    };
    let found = |[root, middle, innermost]: [bool; 3], stated, reverse: bool| {
        let version = |first, strict| {
            let mut innermost_plan = inner(strict);
            innermost_plan.interface.never_relax = innermost;
            let plans: BTreeMap<_, _> = [
                (hash(first + 1), linking(hash(first), middle)),
                (hash(first), innermost_plan),
            ]
            .into();
            (linking(hash(first + 1), root), plans)
        };
        let (old, new) = (version(10, !reverse), version(20, reverse));
        let [old, new] = [&old, &new].map(|(root, plans)| Linked { root, plans });
        assert_eq!(differences(old.root, new.root), BTreeSet::new());
        let found = loosened(old, new, stated).into_iter();
        found.map(|(at, d)| (at, d.kind)).collect::<Vec<_>>()
    };
    let relaxed = [(Some(hash(10)), ConfidentialityRelaxed)];
    let none = [false; 3];
    assert_eq!(found(none, false, false), []);
    for (states, owner) in [
        (none, true),
        ([true, false, false], false),
        ([false, true, false], false),
        ([false, false, true], false),
    ] {
        assert_eq!(found(states, owner, false), relaxed, "{states:?}");
        assert_eq!(found(states, owner, true), [], "{states:?}");
    }
}

#[test]
fn a_linked_plan_without_a_counterpart_counts_as_loosened() {
    let linking = |target| {
        let mut plan = plan();
        let mut used = child(Default::default());
        used.target = target;
        plan.sub_plans.insert(CHILD, used);
        plan
    };
    let [one, two] = [1, 2].map(|n| SubPlanTarget::Plan {
        hash: PlanHash([n; 32]),
    });
    let reference = SubPlanTarget::Reference {
        interface: InterfaceId(14),
    };
    let none = BTreeMap::new();
    let found = |old: &ExecutablePlan, new: &ExecutablePlan, stated| {
        let [old, new] = [old, new].map(|root| Linked { root, plans: &none });
        let found = loosened(old, new, stated).into_iter();
        found.map(|(_, d)| (d.kind, d.at)).collect::<Vec<_>>()
    };
    let (one, two, reference) = (linking(one), linking(two), linking(reference));
    let missing = (Unpaired, Some(CHILD.0));
    assert_eq!(found(&one, &one, true), []);
    assert_eq!(found(&one, &two, true), [missing]);
    assert_eq!(found(&one, &two, false), []);
    assert!(found(&one, &reference, true).contains(&missing));
    assert_eq!(found(&one, &reference, false), []);
    // The pattern is no longer embedded.
    assert!(!found(&one, &plan(), true).contains(&missing));
}

/// The source moves the pattern that the compiler loosened, unchanged or with another
/// change, into a pattern of its own.
#[test]
fn a_linked_plan_is_compared_where_the_source_moved_it() {
    let [strict, loose, moved, frame] = [1, 2, 3, 4].map(|n| PlanHash([n; 32]));
    let inner = |loose: bool| {
        let mut plan = plan();
        if loose {
            plan.views.get_mut(&VIEW).unwrap().label = LabelExpr::Dynamic;
        }
        plan
    };
    let linking = |site: u32, target, view: u32| {
        let mut plan = plan();
        let mut used = child(Default::default());
        used.target = SubPlanTarget::Plan { hash: target };
        plan.sub_plans.insert(SubPlanUseId(site), used);
        let exported = plan.views[&VIEW].clone();
        plan.views = [(ViewId(view), exported)].into();
        plan.interface.verbs = Default::default();
        plan
    };
    let mut changed = inner(true);
    changed.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Int { value: 2 },
    };
    let old = (linking(40, strict, 50), [(strict, inner(false))].into());
    let found = |plans: Vec<(PlanHash, ExecutablePlan)>, root| {
        let new: (_, BTreeMap<_, _>) = (root, plans.into_iter().collect());
        let old: &(_, BTreeMap<_, _>) = &old;
        let [old, new] = [old, &new].map(|(root, plans)| Linked { root, plans });
        let found = loosened(old, new, true).into_iter();
        let found = found.filter(|(at, _)| at.is_some());
        found.map(|(at, d)| (at, d.kind)).collect::<Vec<_>>()
    };
    let relaxed = [(Some(strict), ConfidentialityRelaxed)];
    let again = found(vec![(loose, inner(true))], linking(40, loose, 50));
    assert_eq!(again, relaxed);
    for (hash, plan) in [(loose, inner(true)), (moved, changed)] {
        let plans = vec![(hash, plan), (frame, linking(41, hash, 51))];
        assert_eq!(found(plans, linking(42, frame, 50)), relaxed);
    }
    let kept = vec![(strict, inner(false)), (frame, linking(41, strict, 51))];
    assert_eq!(found(kept, linking(42, frame, 50)), []);
}

#[test]
fn only_a_change_that_can_let_more_through_loosens() {
    let loosens = [ConfidentialityRelaxed, IntegrityRelaxed, Writers, Unpaired];
    let rest = [
        ConfidentialityTightened,
        IntegrityTightened,
        WritersRemoved,
        Sends,
        Stored,
        Interface,
        Reads,
        IdentifierRetired,
        IdentifierAdded,
        Code,
    ];
    assert!(loosens.iter().all(|kind| kind.loosens()));
    assert!(!rest.iter().any(|kind| kind.loosens()));

    // The next version of the source can drop the statement. The compiler cannot.
    let mut stated = plan();
    stated.interface.never_relax = true;
    let kinds = |old: &ExecutablePlan, new: &ExecutablePlan| {
        let found = between(old, new).into_iter();
        found
            .map(|(kind, part, _)| (kind, part))
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&stated, &plan()), [(IntegrityRelaxed, "never relax")]);
    assert_eq!(
        kinds(&plan(), &stated),
        [(IntegrityTightened, "never relax")]
    );
}

#[test]
fn each_axis_of_a_label_is_listed_in_both_directions() {
    let floor = |policy: PolicyDef| {
        changed(|plan| {
            plan.views.get_mut(&VIEW).unwrap().label = LabelExpr::Declared { policy: OTHER };
            plan.policies.insert(OTHER, policy);
            // Only the view's label is under test.
            verb(plan).caller_requirements = None;
        })
        .into_iter()
        .filter(|found| found.1 == "view")
        .map(|found| found.0)
        .collect::<Vec<_>>()
    };
    assert_eq!(floor(readers(&["ada", "bo"])), []);
    assert_eq!(floor(readers(&["ada"])), [ConfidentialityTightened]);
    assert_eq!(
        floor(readers(&["ada", "bo", "di"])),
        [ConfidentialityRelaxed]
    );
    assert_eq!(
        floor(readers(&["di"])),
        [ConfidentialityRelaxed, ConfidentialityTightened]
    );
    // The verifier refuses a view whose label states integrity.
    assert_eq!(floor(evidence("cy")), [ConfidentialityRelaxed]);
    // A view with no declared label shows what its reads allow.
    let dropped = changed(|plan| plan.views.get_mut(&VIEW).unwrap().label = LabelExpr::Dynamic);
    assert_eq!(dropped, [(ConfidentialityRelaxed, "view", Some(7))]);
    // A joined label holds each of its declared policies and computed terms.
    let joined = |plan: &mut ExecutablePlan, second| {
        plan.policies.insert(PolicyId(30), readers(&["di"]));
        let first = LabelExpr::Declared { policy: POLICY };
        let terms = vec![first, second];
        plan.views.get_mut(&VIEW).unwrap().label = LabelExpr::Join { terms };
    };
    let policy = PolicyId(30);
    let relation = RELATION;
    for second in [
        LabelExpr::Declared { policy },
        LabelExpr::Existence { relation },
    ] {
        let tightened = changed(|plan| joined(plan, second));
        assert_eq!(tightened, [(ConfidentialityTightened, "view", Some(7))]);
    }

    let caller = |policy: PolicyDef| {
        changed(|plan| drop(plan.policies.insert(OTHER, policy)))
            .into_iter()
            .map(|found| found.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        caller(evidence("di")),
        [IntegrityRelaxed, IntegrityTightened]
    );
    assert_eq!(
        caller(readers(&["ada"])),
        [IntegrityRelaxed, ConfidentialityTightened]
    );
}

#[test]
fn every_protection_is_listed_as_relaxed_and_as_tightened() {
    let one = || [HANDLER].into_iter().collect::<PlanKeys<_>>();

    // Who can read: scopes, skipped rows, existence and exchange rules.
    for (wide, narrow) in [
        (Scope::PerSpace, Scope::PerUser),
        (Scope::PerUser, Scope::PerSession),
    ] {
        let with = |scope| {
            let mut plan = plan();
            relation(&mut plan).scope = scope;
            plan
        };
        let found = between(&with(narrow), &with(wide));
        assert_eq!(
            found,
            [
                (ConfidentialityRelaxed, "scope", Some(1)),
                (Stored, "scope", Some(1))
            ]
        );
        let found = between(&with(wide), &with(narrow));
        assert_eq!(found[0], (ConfidentialityTightened, "scope", Some(1)));
    }
    let used = FieldUse {
        relation: RELATION,
        field: FIELD,
    };
    let tightens = [ConfidentialityTightened, ConfidentialityRelaxed];
    relaxes(tightens, "scope", 2, |plan| {
        let scopes = [(used.clone(), Scope::PerUser)];
        plan.interface.field_scopes = scopes.into_iter().collect();
    });
    // A scope of a field that is the scope of its relation changes nothing.
    assert_eq!(
        changed(|plan| {
            let scopes = [(used.clone(), Scope::PerSpace)];
            plan.interface.field_scopes = scopes.into_iter().collect();
        }),
        []
    );
    relaxes(tightens, "scope", 4, |plan| {
        plan.inputs.get_mut(&INPUT).unwrap().scope = Some(Scope::PerUser);
    });
    relaxes(tightens, "existence", 1, |plan| {
        relation(plan).policies.existence = Some(POLICY);
    });
    relaxes(tightens, "floor", 1, |plan| {
        relation(plan).policies.declared_floor = Some(POLICY);
    });
    relaxes(READERS, "skipped rows", 1, |plan| {
        relation(plan).allow_skip = true;
    });
    relaxes(READERS, "skipped rows", 8, |plan| {
        query(plan).row_set_mode = RowSetMode::Skip;
    });
    relaxes(READERS, "skipped rows", 8, |plan| {
        let reads = [(QUERY, NodeId(0))];
        plan.interface.listing_reads = reads.into_iter().collect();
    });
    relaxes(READERS, "skipped rows", 7, |plan| {
        plan.interface.listing_exports = [VIEW].into_iter().collect();
    });
    relaxes(READERS, "skipped rows", 1, |plan| {
        plan.interface.listing_relations = [RELATION].into_iter().collect();
    });
    relaxes(READERS, "exchange rule", None, |plan| {
        let policy = ModulePolicy {
            module: [1; 32],
            symbol: "rules".into(),
            rules: vec![],
        };
        plan.interface.module_policies = [([2; 32], policy)].into_iter().collect();
    });
    relaxes(READERS, "exchange rule", None, |plan| {
        let all = [transformation(0, [2; 32])];
        plan.interface.transformations = all.into_iter().collect();
    });
    let stated = changed(|plan| {
        let label = LabelExpr::Declared { policy: POLICY };
        plan.functions[0].result_label = label;
    });
    assert_eq!(stated, [(ConfidentialityRelaxed, "stated label", None)]);
    // The label names the same policy, and the policy other readers.
    let [few, many] = [readers(&["ada"]), readers(&["ada", "bo", "di"])].map(|readers| {
        let mut plan = plan();
        let policy = PolicyId(30);
        plan.policies.insert(policy, readers);
        plan.functions[0].result_label = LabelExpr::Declared { policy };
        plan
    });
    assert_eq!(
        between(&few, &many),
        [(ConfidentialityRelaxed, "stated label", None)]
    );
    assert_eq!(
        between(&many, &few),
        [(ConfidentialityTightened, "stated label", None)]
    );

    // What evidence is asked for: of a caller, a gesture, an event, the data
    // that it refers to, a stored value, and a value in a function.
    relaxes(EVIDENCE, "caller", 6, |plan| {
        verb(plan).caller_requirements = None;
    });
    relaxes(EVIDENCE, "gesture", 5, |plan| {
        plan.interface.reviewed_writers = Default::default();
    });
    relaxes(EVIDENCE, "sender role", 5, |plan| {
        plan.interface.sender_handlers = one();
    });
    relaxes(MORE_EVIDENCE, "owner only", 5, |plan| {
        plan.interface.owner_handlers = one();
    });
    relaxes(MORE_EVIDENCE, "gesture", 5, |plan| {
        plan.interface.trusted_actions = [(HANDLER, OTHER)].into_iter().collect();
    });
    relaxes(MORE_EVIDENCE, "event", 5, |plan| {
        let fields = [(FIELD, OTHER)].into_iter().collect();
        plan.interface.event_floors = [(HANDLER, fields)].into_iter().collect();
    });
    relaxes(MORE_EVIDENCE, "referenced data", 5, |plan| {
        let requirement = MemberRequirement {
            via: FIELD,
            interface: InterfaceId(14),
            export: ExportFieldId(2),
            policy: OTHER,
        };
        let fields = [(FIELD, requirement)].into_iter().collect();
        plan.interface.member_requirements = [(HANDLER, fields)].into_iter().collect();
    });
    // The requirement is on another field of the referenced data.
    let [old, new] = [2, 3].map(|export| {
        let mut plan = plan();
        let requirement = MemberRequirement {
            via: FIELD,
            interface: InterfaceId(14),
            export: ExportFieldId(export),
            policy: OTHER,
        };
        let fields = [(FIELD, requirement)].into_iter().collect();
        plan.interface.member_requirements = [(HANDLER, fields)].into_iter().collect();
        plan
    });
    assert_eq!(
        between(&old, &new),
        [
            (IntegrityRelaxed, "referenced data", Some(5)),
            (IntegrityTightened, "referenced data", Some(5))
        ]
    );
    for (part, at) in [
        ("authorship", 1),
        ("represented principal", 1),
        ("authorized writers", 1),
    ] {
        relaxes(MORE_EVIDENCE, part, at, |plan| {
            let policies = &mut relation(plan).policies;
            *match part {
                "authorship" => &mut policies.authorship,
                "authorized writers" => &mut policies.authorized_writers,
                _ => &mut policies.represented_principal,
            } = Some(OTHER);
        });
    }
    let checked = |requirement| Operation::LabelMeets {
        value: ValueId(0),
        requirement,
    };
    // The function belongs to the handler and to the request.
    for at in [5, 9] {
        relaxes(MORE_EVIDENCE, "checked value", at, |plan| {
            operation(plan, checked(OTHER));
        });
        relaxes(MORE_EVIDENCE, "checked value", at, |plan| {
            let (value, meets) = (ValueId(0), ValueId(1));
            operation(plan, Operation::RequireIntegrity { value, meets });
        });
        // One of two checks is gone.
        let twice = |plan: &mut ExecutablePlan, count| {
            for _ in 0..count {
                let (value, meets) = (ValueId(0), ValueId(1));
                operation(plan, checked(OTHER));
                operation(plan, Operation::RequireIntegrity { value, meets });
            }
        };
        let [old, new] = [2, 1].map(|count| {
            let mut plan = plan();
            twice(&mut plan, count);
            plan
        });
        let lost = (IntegrityRelaxed, "checked value", Some(at));
        assert!(between(&old, &new).contains(&lost));
        // The check is in a function that the first one calls.
        relaxes(MORE_EVIDENCE, "checked value", at, |plan| {
            plan.functions.push(function());
            operation(plan, checked(OTHER));
            plan.functions.swap(0, 1);
            plan.functions[0].calls = [FunctionId(1)].into();
        });
    }
    // The same number, with another policy.
    let policies = [evidence("cy"), evidence("di")].map(|policy| {
        let mut plan = plan();
        operation(&mut plan, checked(PolicyId(30)));
        plan.policies.insert(PolicyId(30), policy);
        plan
    });
    let [old, new] = &policies;
    assert!(between(old, new).contains(&(IntegrityRelaxed, "checked value", Some(5))));
    relaxes(MORE_EVIDENCE, "checked value", 8, |plan| {
        operation(plan, checked(OTHER));
        filter(plan);
    });

    // What the page asks of a value and of a gesture.
    let sink = |sink| {
        move |plan: &mut ExecutablePlan| {
            template(plan).holes.get_mut(&HoleId(0)).unwrap().sink = sink;
        }
    };
    let boundary = |policy| sink(SinkClass::Trusted { policy });
    relaxes(tightens, "boundary", 11, boundary(POLICY));
    // More readers under a ceiling let fewer values pass.
    let [low, high] = [readers(&["ada", "bo", "di"]), readers(&["ada"])].map(|policy| {
        let mut plan = plan();
        plan.policies.insert(PolicyId(30), policy);
        boundary(PolicyId(30))(&mut plan);
        plan
    });
    assert_eq!(
        between(&low, &high),
        [(ConfidentialityRelaxed, "boundary", Some(11))]
    );
    assert_eq!(
        between(&high, &low),
        [(ConfidentialityTightened, "boundary", Some(11))]
    );
    // One of two values leaves the boundary.
    let [two, one_left] = [SinkClass::Trusted { policy: POLICY }, SinkClass::Text].map(|other| {
        let mut plan = plan();
        boundary(POLICY)(&mut plan);
        let hole = template(&mut plan).holes[&HoleId(0)].clone();
        let hole = Hole {
            sink: other,
            ..hole
        };
        template(&mut plan).holes.insert(HoleId(1), hole);
        plan
    });
    assert_eq!(
        between(&two, &one_left),
        [(ConfidentialityRelaxed, "boundary", Some(11))]
    );
    let component = |property: &str| {
        let mut plan = plan();
        let value = ConstantId(0);
        template(&mut plan).root = TemplateNode::Component {
            component: "cf-cfc-authorship".into(),
            properties: [(property.into(), Attribute::Constant { value })].into(),
            events: Default::default(),
            children: vec![],
        };
        plan
    };
    let found = between(&component("requiredTextIntegrity"), &component("author"));
    assert_eq!(
        found,
        [
            (IntegrityRelaxed, "required text", Some(11)),
            (Sends, "page sink", Some(11))
        ]
    );
    let found = between(&component("author"), &component("requiredTextIntegrity"));
    assert!(found.contains(&(IntegrityTightened, "required text", Some(11))));
    relaxes(MORE_EVIDENCE, "callers", 5, |plan| {
        handler(plan).bound = false;
    });
    relaxes(MORE_EVIDENCE, "callers", 5, |plan| {
        handler(plan).exported_verb = None;
    });
    let reviewed = |plan: &mut ExecutablePlan, pattern: &str| {
        plan.constants.truncate(1);
        let mut attributes = Vec::new();
        for (name, value) in [
            ("data-ui-action", "save"),
            ("data-ui-pattern", pattern),
            ("data-ui-event-integrity", "seen"),
        ] {
            let value = Literal::String {
                value: value.into(),
            };
            let constant = Constant::Value { ty: TEXT, value };
            let value = ConstantId(plan.constants.len() as u32);
            plan.constants.push(constant);
            attributes.push((name.into(), Attribute::Constant { value }));
        }
        let TemplateNode::Element {
            attributes: all,
            events,
            ..
        } = &mut template(plan).root
        else {
            unreachable!()
        };
        *all = attributes.into_iter().collect();
        for event in events.values_mut() {
            event.target = EventBindingTarget::Reviewed {
                handler: HANDLER,
                node: 1,
                discloses: Default::default(),
            };
        }
    };
    relaxes(MORE_EVIDENCE, "reviewed event", 11, |plan| {
        reviewed(plan, "dialog");
    });
    let [old, new] = ["dialog", "banner"].map(|pattern| {
        let mut plan = plan();
        reviewed(&mut plan, pattern);
        plan
    });
    assert_eq!(
        between(&old, &new),
        [
            (IntegrityRelaxed, "reviewed event", Some(11)),
            (IntegrityTightened, "reviewed event", Some(11))
        ]
    );
}

/// Filters the rows of the query with the only function.
fn filter(plan: &mut ExecutablePlan) {
    let from = query(plan).output.clone();
    let predicate = FunctionId(0);
    query(plan).nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Filter { from, predicate },
    });
}

#[test]
fn a_higher_ceiling_lets_more_pass() {
    const HIGH: PolicyId = PolicyId(20);
    const LOW: PolicyId = PolicyId(21);
    let written = |old: Option<PolicyId>, new: Option<PolicyId>| {
        let with = |ceiling| {
            let mut plan = plan();
            plan.policies.insert(HIGH, readers(&["ada"]));
            plan.policies.insert(LOW, readers(&["ada", "bo", "di"]));
            field(&mut plan).write_ceiling = ceiling;
            plan
        };
        let found = differences(&with(old), &with(new));
        let part = |d: &Difference| d.part == "write ceiling" || d.kind == Code;
        assert!(found.iter().all(part));
        found.into_iter().map(|d| d.kind).collect::<Vec<_>>()
    };
    assert_eq!(written(Some(LOW), Some(HIGH)), [ConfidentialityRelaxed]);
    assert_eq!(written(Some(HIGH), Some(LOW)), [ConfidentialityTightened]);
    // Without a ceiling the floor, for `ada` and `bo`, bounds a write.
    assert_eq!(written(None, Some(HIGH)), [ConfidentialityRelaxed]);
    assert_eq!(written(None, Some(LOW)), [ConfidentialityTightened]);
    assert_eq!(written(None, Some(POLICY)), [Code]);

    let requested = |old: Option<PolicyId>, new: Option<PolicyId>| {
        let with = |ceiling| {
            let mut plan = plan();
            plan.policies.insert(HIGH, readers(&["ada"]));
            plan.policies.insert(LOW, readers(&["ada", "bo", "di"]));
            plan.rules.get_mut(&RULE).unwrap().principal = RulePrincipal::Writer {
                site: SiteId([0; 32]),
                scope: Scope::PerSpace,
                output: ROW,
                agent: true,
                ceiling,
            };
            plan
        };
        let found = differences(&with(old), &with(new));
        assert!(found.iter().all(|d| d.part == "ceiling"));
        found.into_iter().map(|d| d.kind).collect::<Vec<_>>()
    };
    assert_eq!(requested(Some(LOW), Some(HIGH)), [ConfidentialityRelaxed]);
    assert_eq!(requested(Some(HIGH), Some(LOW)), [ConfidentialityTightened]);
    // Nothing bounds a request that states no ceiling.
    assert_eq!(requested(Some(HIGH), None), [ConfidentialityRelaxed]);
    assert_eq!(requested(None, Some(HIGH)), [ConfidentialityTightened]);
}

#[test]
fn every_kind_of_change_is_listed_at_its_number() {
    // Requirements of a field.
    assert_eq!(
        changed(|plan| field(plan).floor = None),
        [(ConfidentialityRelaxed, "floor", Some(2))]
    );
    // The rule of a relation holds for its fields. A restriction that moves there
    // lets nobody else read the field, and one that moves back does.
    let mut moved = plan();
    let floor = field(&mut moved).floor.take();
    relation(&mut moved).policies.declared_floor = floor;
    let tightened = [(ConfidentialityTightened, "floor", Some(1))];
    assert_eq!(between(&plan(), &moved), tightened);
    let relaxed = [(ConfidentialityRelaxed, "floor", Some(1))];
    assert_eq!(between(&moved, &plan()), relaxed);
    let mut own = plan();
    field(&mut own).floor = Some(OTHER);
    let mut inherited = own.clone();
    let floor = field(&mut inherited).floor.take();
    relation(&mut inherited).policies.declared_floor = floor;
    assert_eq!(
        between(&own, &inherited),
        [(IntegrityTightened, "floor", Some(1))]
    );
    field(&mut inherited).ty.requires_integrity = Some(OTHER);
    let mut restricted = inherited.clone();
    field(&mut restricted).floor = Some(POLICY);
    assert_eq!(
        between(&inherited, &restricted),
        [(ConfidentialityTightened, "floor", Some(2))]
    );
    assert_eq!(
        changed(|plan| field(plan).ty.requires_integrity = Some(OTHER)),
        [(IntegrityTightened, "field type", Some(2))]
    );

    // Writers, declared and actual.
    let writer = |plan: &mut ExecutablePlan| {
        let mut policy = readers(&["ada", "bo"]);
        policy.authorized_writers = Some(readers(&["ada"]).confidentiality);
        plan.policies.insert(PolicyId(13), policy);
        field(plan).floor = Some(PolicyId(13));
    };
    assert_eq!(
        changed(writer),
        [
            (IntegrityTightened, "floor", Some(2)),
            (WritersRemoved, "floor", Some(2))
        ]
    );
    assert_eq!(
        changed(|plan| handler(plan).effects.removes = [RELATION].into()),
        [(Writers, "handler", Some(5))]
    );
    assert_eq!(
        changed(|plan| handler(plan).effects.writes_through_parameters.clear()),
        [(WritersRemoved, "handler", Some(5))]
    );
    // A second handler, and a second rule.
    let second = |plan: &mut ExecutablePlan| {
        let handler = handler(plan).clone();
        plan.handlers.insert(HandlerId(20), handler);
    };
    let found = [
        (Writers, "handler", Some(20)),
        (Interface, "handler", Some(20)),
    ];
    assert_eq!(changed(second), found);
    let mut two = plan();
    second(&mut two);
    // A handler that is gone writes nothing more.
    let gone = [
        (WritersRemoved, "handler", Some(20)),
        (Interface, "handler", Some(20)),
    ];
    assert_eq!(between(&two, &plan()), gone);
    assert_eq!(
        changed(|plan| {
            second(plan);
            let handler = plan.handlers.get_mut(&HandlerId(20)).unwrap();
            handler.effects.writes_through_parameters.clear();
        }),
        [(Interface, "handler", Some(20))]
    );
    let mut other = two.clone();
    other.rules.get_mut(&RULE).unwrap().handler = HandlerId(20);
    let found = [(Writers, "rule", Some(10)), (Sends, "rule", Some(10))];
    assert_eq!(between(&two, &other), found);
    let mut two = plan();
    let rule = two.rules[&RULE].clone();
    two.rules.insert(RuleId(20), rule);
    let found = [(Writers, "rule", Some(20)), (Sends, "rule", Some(20))];
    assert_eq!(between(&plan(), &two), found);
    let gone = [
        (WritersRemoved, "rule", Some(20)),
        (Sends, "rule", Some(20)),
    ];
    assert_eq!(between(&two, &plan()), gone);
    // Another parameter bound to the same input writes one more field.
    assert_eq!(
        changed(|plan| {
            let handler = handler(plan);
            handler.state.insert(ParameterId(1), INPUT);
            let writes = &mut handler.effects.writes_through_parameters;
            writes.insert(ParameterId(1), [FieldId(20)].into());
        }),
        [(Writers, "handler", Some(5))]
    );
    // The same input refers to another field.
    let refers = |field| {
        let mut plan = plan();
        plan.inputs.get_mut(&INPUT).unwrap().ty = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field,
            },
        });
        plan
    };
    assert_eq!(
        between(&refers(FIELD), &refers(FieldId(20))),
        [(Writers, "input", Some(4)), (Interface, "input", Some(4))]
    );
    assert_eq!(
        between(&plan(), &refers(FIELD)),
        [(Writers, "input", Some(4)), (Interface, "input", Some(4))]
    );
    assert_eq!(
        between(&refers(FIELD), &plan()),
        [
            (WritersRemoved, "input", Some(4)),
            (Interface, "input", Some(4))
        ]
    );
    // The same writes through a parameter at another position.
    assert_eq!(
        changed(|plan| {
            let handler = handler(plan);
            handler.state = [(ParameterId(3), INPUT)].into();
            let through = [(ParameterId(3), [FIELD].into())];
            handler.effects.writes_through_parameters = through.clone().into();
            handler.effects.reads.through_parameters = through.into();
        }),
        []
    );
    let number = SubPlanUseId(13);
    assert_eq!(
        changed(|plan| relation(plan).owner_column = Some(FIELD)),
        [(WritersRemoved, "owner", Some(1))]
    );
    let mut owned = plan();
    relation(&mut owned).owner_column = Some(FIELD);
    assert_eq!(between(&owned, &plan()), [(Writers, "owner", Some(1))]);
    assert_eq!(
        changed(|plan| relation(plan).kind = RowKind::Statement { subject: FIELD }),
        [(WritersRemoved, "statement", Some(1))]
    );
    let mut statement = plan();
    relation(&mut statement).kind = RowKind::Statement { subject: FIELD };
    assert_eq!(
        between(&statement, &plan()),
        [(Writers, "statement", Some(1))]
    );
    let holes = || [(HoleId(0), INPUT)].into_iter().collect();
    let mut edited = plan();
    edited.interface.text_editors = [(VIEW, holes())].into_iter().collect();
    let gone = [(WritersRemoved, "editor", Some(7))];
    assert_eq!(between(&edited, &plan()), gone);
    assert_eq!(
        changed(|plan| {
            plan.interface.text_editors = [(VIEW, holes())].into_iter().collect();
        }),
        [(Writers, "editor", Some(7))]
    );
    assert_eq!(
        changed(|plan| {
            plan.interface.region_editors = [(TEMPLATE, holes())].into_iter().collect();
        }),
        [(Writers, "editor", Some(11))]
    );
    assert_eq!(
        changed(|plan| {
            let (handler, input) = (HANDLER, INPUT);
            let captures = [(INPUT, VerbCapture { handler, input })];
            let captures = [(number, captures.into_iter().collect())];
            plan.interface.verb_captures = captures.into_iter().collect();
        }),
        [(Writers, "embedded pattern", Some(13))]
    );
    assert_eq!(
        changed(|plan| {
            plan.rules.get_mut(&RULE).unwrap().principal = RulePrincipal::InstanceOwner;
        }),
        [(Writers, "rule", Some(10))]
    );

    // What leaves: a request, an event and the sinks of a page.
    assert_eq!(
        changed(|plan| request(plan).sink = "mail".into()),
        [(Sends, "sink", Some(9))]
    );
    assert_eq!(
        changed(|plan| request(plan).response = TEXT),
        [(Sends, "response", Some(9))]
    );
    assert_eq!(
        changed(|plan| handler(plan).effects.effects = [REQUEST].into()),
        [(Sends, "handler", Some(5))]
    );
    // A press on "Order" now leaves its evidence in a text.
    let command = |plan: &mut ExecutablePlan| {
        let (relation, field) = (RELATION, FIELD);
        let columns = PlanKeys::from([FieldUse { relation, field }]);
        let order = CommandControl {
            handler: HANDLER,
            action: "Order".into(),
            surface: "Bakery".into(),
            integrity: vec!["Bakery".into()],
        };
        plan.interface.commands.insert(order, columns);
    };
    assert_eq!(changed(command), [(Sends, "command", Some(5))]);
    // A command that stays is no change.
    let (mut old, mut new) = (plan(), plan());
    command(&mut old);
    command(&mut new);
    request(&mut new).sink = "mail".into();
    assert_eq!(between(&old, &new), [(Sends, "sink", Some(9))]);
    assert_eq!(
        changed(|plan| {
            template(plan).holes.get_mut(&HoleId(0)).unwrap().sink = SinkClass::Url;
        }),
        [(Sends, "page sink", Some(11))]
    );
    assert_eq!(
        changed(|plan| {
            let TemplateNode::Element { events, .. } = &mut template(plan).root else {
                unreachable!()
            };
            events.clear();
        }),
        [(Sends, "page event", Some(11))]
    );
    assert_eq!(
        changed(|plan| {
            plan.functions[0].body.instructions.push(Instruction {
                result: None,
                operation: Operation::Embedding {
                    sink: "vectors".into(),
                    text: ValueId(0),
                },
            });
        }),
        [(Sends, "embedding", None)]
    );

    // Stored data, the interface and reads.
    assert_eq!(
        changed(|plan| field(plan).ty = typed(TEXT)),
        [(Stored, "field type", Some(2))]
    );
    assert_eq!(
        changed(|plan| {
            let Constant::Value { value, .. } = &mut plan.constants[0] else {
                unreachable!()
            };
            *value = Literal::Int { value: 2 };
        }),
        [(Stored, "default", Some(2))]
    );
    assert_eq!(
        changed(|plan| verb(plan).result = TEXT),
        [(Interface, "verb", Some(6))]
    );
    assert_eq!(
        changed(|plan| plan.interface.outputs.clear()),
        [(Interface, "output", Some(7))]
    );
    assert_eq!(
        changed(|plan| plan.queries.get_mut(&QUERY).unwrap().inputs.clear()),
        [(Reads, "query", Some(8))]
    );
    assert_eq!(
        changed(|plan| plan.queries.get_mut(&QUERY).unwrap().viewer_dependent = true),
        [(Reads, "viewer", Some(8))]
    );
    assert_eq!(
        changed(|plan| handler(plan).effects.reads = Default::default()),
        [(Reads, "handler", Some(5))]
    );
    assert_eq!(
        changed(|plan| {
            handler(plan).state.insert(ParameterId(1), InputId(20));
        }),
        [(Reads, "handler", Some(5))]
    );
    // The query reads the same relation, and its function another field.
    let [old, new] = [FIELD, FieldId(20)].map(|field| {
        let mut plan = plan();
        filter(&mut plan);
        let relation = RELATION;
        let fields = [FieldUse { relation, field }].into();
        plan.functions[0].effects.reads.fields = fields;
        plan
    });
    assert_eq!(between(&old, &new), [(Reads, "query", Some(8))]);
    assert_eq!(
        changed(|plan| {
            let names = [(ROW, vec!["count".into()])];
            plan.interface.record_names = names.into_iter().collect();
        }),
        [(Interface, "exports", None)]
    );
    // The report tells names that a later compiler adds from names that an
    // author changes.
    let [unnamed, named, renamed] = [None, Some("count"), Some("total")].map(|name| {
        let mut plan = plan();
        let verb = *plan.interface.verbs.first_key_value().unwrap().0;
        let names = name.map(|name| (verb, vec![name.into()]));
        plan.interface.verb_arguments = names.into_iter().collect();
        plan
    });
    for (old, new, part) in [
        (&unnamed, &named, "argument names added"),
        (&named, &renamed, "argument names"),
    ] {
        let changes = between(old, new);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!((changes[0].0, changes[0].1), (Interface, part));
    }
    // The same for a verb that the plan calls.
    let [unnamed, named, renamed] = [None, Some("from"), Some("sender")].map(|name| {
        let mut plan = plan();
        let called = name.map(|name| {
            let verbs = [(VERB, vec![name.into()])].into_iter().collect();
            (InterfaceId(14), verbs)
        });
        plan.interface.member_arguments = called.into_iter().collect();
        plan
    });
    for (old, new, part) in [
        (&unnamed, &named, "argument names added"),
        (&named, &renamed, "argument names"),
        (&named, &unnamed, "argument names"),
    ] {
        assert_eq!(between(old, new), [(Interface, part, Some(6))]);
    }
    // Two fields of one type change places. A stored record has no names, so
    // the new code reads the first value as the second.
    let [old, new] = [["width", "height"], ["height", "width"]].map(|names| {
        let mut plan = plan();
        let record = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Record {
            fields: [(0, typed(INT)), (1, typed(INT))].into(),
        });
        field(&mut plan).ty = typed(record);
        let names = [(record, names.map(Text::from).into())];
        plan.interface.record_names = names.into_iter().collect();
        plan
    });
    assert_eq!(
        between(&old, &new),
        [
            (Stored, "field type", Some(2)),
            (Interface, "exports", None)
        ]
    );
    let contract = |allow_skip| MinimumInterface {
        inputs: Default::default(),
        outputs: Default::default(),
        queries: Default::default(),
        verbs: Default::default(),
        allow_skip,
    };
    let [strict, skips] = [false, true].map(|allow_skip| {
        let mut plan = plan();
        let contracts = [(InterfaceId(14), contract(allow_skip))];
        plan.interface.requires = contracts.into();
        plan
    });
    assert_eq!(
        between(&strict, &skips),
        [(ConfidentialityRelaxed, "skipped rows", Some(14))]
    );
    assert_eq!(
        between(&plan(), &strict),
        [(Interface, "required interface", Some(14))]
    );
}

#[test]
fn a_requirement_inside_a_type_is_found_behind_an_equal_shape() {
    let nested = |requires_integrity| {
        let mut plan = plan();
        plan.types.push(TypeDef::Record {
            fields: [(
                0,
                FieldType {
                    requires_integrity,
                    ..typed(INT)
                },
            )]
            .into(),
        });
        plan.types.push(TypeDef::Array { element: TypeId(4) });
        handler(&mut plan).result = TypeId(5);
        plan
    };
    let found = differences(&nested(Some(OTHER)), &nested(None));
    let expected = Difference {
        kind: IntegrityRelaxed,
        part: "result",
        at: Some(5),
    };
    assert_eq!(found, [expected].into());
}

#[test]
fn a_requirement_that_is_gone_is_found_beside_another_change_of_its_type() {
    let result = |ty: TypeDef| {
        let mut plan = plan();
        plan.types.push(TypeDef::Row {
            fields: [(FIELD, typed(INT))].into(),
        });
        plan.types.push(ty);
        handler(&mut plan).result = TypeId(5);
        plan
    };
    let field = |requires_integrity| FieldType {
        requires_integrity,
        ..typed(INT)
    };
    let record = |requirement, more: &[u32]| {
        let more = more.iter().map(|&id| (id, typed(TEXT)));
        let fields = [(0, field(requirement))].into_iter().chain(more);
        TypeDef::Record {
            fields: fields.collect(),
        }
    };
    let expected = [
        (IntegrityRelaxed, "result", Some(5)),
        (Interface, "result", Some(5)),
    ];
    let (old, new) = (record(Some(OTHER), &[]), record(None, &[1]));
    assert_eq!(between(&result(old), &result(new)), expected);

    // Behind a case, a parameter and a reference that changed as well.
    let wrap = |requirement, wrapped: TypeDef| {
        let mut plan = result(wrapped);
        plan.types[4] = TypeDef::Row {
            fields: [(FIELD, field(requirement))].into(),
        };
        plan
    };
    let inner = TypeId(4);
    let union = |cases: &[(u32, TypeId)]| TypeDef::Union {
        cases: cases.iter().copied().collect(),
    };
    let signature = |parameters: Vec<TypeId>| TypeDef::Signature {
        parameters,
        result: INT,
    };
    let reference = |field| TypeDef::Reference {
        kind: RefKind::FieldRef {
            row_type: inner,
            field: FieldId(field),
        },
    };
    for (old, new) in [
        (union(&[(0, inner)]), union(&[(0, inner), (1, TEXT)])),
        (signature(vec![inner]), signature(vec![inner, TEXT])),
        (reference(2), reference(3)),
    ] {
        let found = between(&wrap(Some(OTHER), old), &wrap(None, new));
        assert_eq!(found, expected);
    }
}

#[test]
fn the_exports_and_embedded_parts_of_a_plan_are_listed() {
    let interface =
        |change: &dyn Fn(&mut InterfaceDef)| changed(|plan| change(&mut plan.interface));
    let embedded = |kind| [(kind, "embedded pattern", Some(13))];
    assert_eq!(
        interface(&|all| all.ref_outputs = [(CHILD, ExportFieldId(2))].into_iter().collect()),
        embedded(Reads)
    );
    assert_eq!(
        interface(&|all| {
            let binding = Binding::Input { input: INPUT };
            all.ref_sites = [(CHILD, binding)].into_iter().collect();
        }),
        embedded(Reads)
    );
    assert_eq!(
        interface(&|all| all.ref_inputs = [(ExportFieldId(13), INPUT)].into_iter().collect()),
        embedded(Reads)
    );
    assert_eq!(
        interface(&|all| {
            let (instance, export) = (INPUT, ExportFieldId(2));
            let input = MemberInput { instance, export };
            all.member_inputs = [(InputId(13), input)].into_iter().collect();
        }),
        embedded(Reads)
    );
    assert_eq!(
        interface(&|all| {
            let (input, rows) = (INPUT, vec![]);
            let rows = CollectionDefault { input, rows };
            all.collection_defaults = [(RELATION, rows)].into_iter().collect();
        }),
        [(Stored, "first rows", Some(1))]
    );
    assert_eq!(
        interface(&|all| all.opened_handlers = [HANDLER].into_iter().collect()),
        [(Interface, "result", Some(5))]
    );
    assert_eq!(
        interface(&|all| all.delegate = Some(INPUT)),
        [(Interface, "exports", None)]
    );
    assert_eq!(
        interface(&|all| all.sequences = [VIEW].into_iter().collect()),
        [(Interface, "sequence", Some(7))]
    );

    let setter = |field| {
        let mut plan = plan();
        let setter = MemberSetter {
            field: ExportFieldId(field),
            verb: ContractVerb {
                name: name("set"),
                argument_row_type: ROW,
                result: INT,
                caller_requirements: None,
            },
        };
        let setters = [(VERB, setter)].into_iter().collect();
        plan.interface.member_setters = [(InterfaceId(14), setters)].into_iter().collect();
        plan
    };
    let writes = [(Writers, "setter", Some(14))];
    assert_eq!(between(&setter(2), &setter(3)), writes);
    assert_eq!(between(&plan(), &setter(2)), writes);
    let gone = [(WritersRemoved, "setter", Some(14))];
    assert_eq!(between(&setter(2), &plan()), gone);

    let provided = |ty| {
        let mut plan = plan();
        let field = ContractField {
            name: name("count"),
            ty: typed(ty),
        };
        let contract = MinimumInterface {
            inputs: Default::default(),
            outputs: [(ExportFieldId(2), field)].into(),
            queries: [(
                ExportQueryId(7),
                ContractQuery {
                    name: name("rows"),
                    parameters: vec![],
                    row_type: ROW,
                },
            )]
            .into(),
            verbs: Default::default(),
            allow_skip: false,
        };
        plan.interface.provides = [(InterfaceId(14), contract)].into();
        plan
    };
    assert_eq!(
        between(&provided(INT), &provided(TEXT)),
        [(Interface, "provided interface", Some(14))]
    );

    let guest = |grants: Vec<Text>| {
        let mut plan = plan();
        let file = |path: &str| GuestFile {
            specifier: path.into(),
            path: path.into(),
            hash: [0; 32],
            size: 0,
            media_type: "text/plain".into(),
        };
        let frame = GuestFrame {
            version: 1,
            document: file("index.html"),
            script: file("guest.js"),
            assets: vec![],
            grants,
            bindings: vec![],
        };
        template(&mut plan).root = TemplateNode::Guest {
            frame: Box::new(frame),
            events: Default::default(),
        };
        plan
    };
    assert_eq!(
        between(&guest(vec![]), &guest(vec!["downloads".into()])),
        [(Sends, "guest", Some(11))]
    );
}

#[test]
fn every_kind_has_a_name_of_its_own() {
    let kinds = [
        ConfidentialityRelaxed,
        IntegrityRelaxed,
        ConfidentialityTightened,
        IntegrityTightened,
        Writers,
        WritersRemoved,
        Sends,
        Stored,
        Interface,
        Reads,
        IdentifierRetired,
        IdentifierAdded,
        Unpaired,
        Code,
    ];
    let names: BTreeSet<_> = kinds.into_iter().map(Kind::name).collect();
    assert_eq!(names.len(), kinds.len());
    assert!(names.contains("integrity relaxed"));
}

#[test]
fn the_type_inside_a_type_is_compared_without_its_position() {
    // The inner type is at another position where an unused one precedes it.
    let result = |before: usize, field: &FieldType, wrap: &dyn Fn(TypeId) -> TypeDef| {
        let mut plan = plan();
        plan.types.extend(vec![TypeDef::Bool; before]);
        let inner = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Row {
            fields: [(FIELD, field.clone())].into(),
        });
        plan.types.push(wrap(inner));
        handler(&mut plan).result = TypeId(inner.0 + 1);
        plan
    };
    let required = FieldType {
        requires_integrity: Some(OTHER),
        ..typed(INT)
    };
    let interface = InterfaceId(14);
    let refer = |kind| TypeDef::Reference { kind };
    let wraps: [&dyn Fn(TypeId) -> TypeDef; 12] = [
        &|element| TypeDef::Array { element },
        &|element| TypeDef::Set { element },
        &|value| TypeDef::Optional { value },
        &|value| TypeDef::Available { value },
        &|value| TypeDef::Map { key: TEXT, value },
        &|row_type| refer(RefKind::RowRef { row_type }),
        &|row_type| {
            refer(RefKind::Writable {
                row_type,
                field: FIELD,
            })
        },
        &|row_type| refer(RefKind::Collection { row_type }),
        &|row_type| refer(RefKind::Output { row_type }),
        &|signature| refer(RefKind::Query { signature }),
        &|signature| refer(RefKind::Verb { signature }),
        &|owner| refer(RefKind::PerRowRef { interface, owner }),
    ];
    for wrap in wraps {
        let old = result(0, &required, wrap);
        assert_eq!(between(&old, &result(1, &required, wrap)), []);
        assert_eq!(
            between(&old, &result(1, &typed(INT), wrap)),
            [(IntegrityRelaxed, "result", Some(5))]
        );
    }

    // A reference without an inner type holds permanent numbers only.
    let changed_result = [(Interface, "result", Some(5))];
    let members = |interface| {
        let interface = InterfaceId(interface);
        result(0, &required, &|_| refer(RefKind::Members { interface }))
    };
    assert_eq!(between(&members(14), &members(15)), changed_result);
    // A type that the plan does not have is another type.
    let missing = changed(|plan| handler(plan).result = TypeId(99));
    assert_eq!(missing, changed_result);
}

#[test]
fn an_index_is_compared_without_the_positions_of_its_functions() {
    let site = || SiteId([1; 32]);
    let with = |index: IndexDef| {
        let mut plan = plan();
        let indexes = &mut relation(&mut plan).indexes;
        indexes.insert(SearchIndexId(0), index);
        plan
    };
    let filter = |id| Some(FunctionId(id));
    let text = |id| IndexDef::Text {
        site: site(),
        fields: vec![],
        filter: filter(id),
    };
    let vector = |id, metric| IndexDef::Vector {
        site: site(),
        key: FIELD,
        metric,
        filter: filter(id),
    };
    let search = |id, prefix| IndexDef::Search {
        site: site(),
        key: FunctionId(id),
        filter: filter(id),
        parts: vec![FunctionId(id)],
        spec: SearchSpec::Text {
            weights: None,
            any: false,
            prefix,
        },
    };
    let (near, far) = (Metric::Cosine, Metric::Euclidean);
    for (old, new) in [
        (text(0), text(1)),
        (vector(0, near.clone()), vector(1, near.clone())),
        (search(0, false), search(1, false)),
    ] {
        assert_ne!(old, new);
        assert_eq!(between(&with(old), &with(new)), []);
    }
    for (old, new) in [
        (text(0), IndexDef::Owner),
        (vector(0, near), vector(0, far)),
        (search(0, false), search(0, true)),
    ] {
        assert_eq!(
            between(&with(old), &with(new)),
            [(Stored, "index", Some(1))]
        );
    }
}

#[test]
fn a_write_ceiling_is_compared_with_the_bound_that_the_other_plan_has() {
    let ceiling = |existence, stated| {
        let mut plan = plan();
        let policies = &mut relation(&mut plan).policies;
        policies.declared_floor = Some(POLICY);
        policies.existence = existence;
        policies.write_ceiling = stated;
        plan
    };
    // The floor bounds a new row already.
    let bounded = Some(POLICY);
    assert_eq!(
        between(&ceiling(bounded, None), &ceiling(bounded, bounded)),
        []
    );
    // Without one, only public data could decide that the row exists.
    let relaxed = [(ConfidentialityRelaxed, "write ceiling", Some(1))];
    let tightened = [(ConfidentialityTightened, "write ceiling", Some(1))];
    let (none, stated) = (ceiling(None, None), ceiling(None, bounded));
    assert_eq!(between(&none, &stated), relaxed);
    assert_eq!(between(&stated, &none), tightened);
}

#[test]
fn what_a_bound_query_verb_or_request_passes_is_compared_without_positions() {
    let input = |id, ty| {
        changed(|plan| {
            let id = ParameterId(id);
            let source = ParameterSource::Caller;
            let parameters = vec![Parameter { id, ty, source }];
            let input = plan.inputs.get_mut(&INPUT).unwrap();
            input.kind = InputKind::Query { parameters };
        })
    };
    assert_eq!(input(0, INT), [(Interface, "input", Some(4))]);
    let asks = |id, ty| {
        let mut plan = plan();
        let id = ParameterId(id);
        let source = ParameterSource::Caller;
        let parameters = vec![Parameter { id, ty, source }];
        let input = plan.inputs.get_mut(&INPUT).unwrap();
        input.kind = InputKind::Query { parameters };
        plan
    };
    assert_eq!(between(&asks(0, INT), &asks(1, INT)), []);
    assert_eq!(
        between(&asks(0, INT), &asks(0, TEXT)),
        [(Interface, "input", Some(4))]
    );

    // A handler sends to a verb that it receives as state.
    let sends = |parameter, bound| {
        let mut plan = plan();
        let parameter = ParameterId(parameter);
        let handler = handler(&mut plan);
        handler.state = [(parameter, bound)].into();
        handler.effects = EffectSummary {
            sends: [EventTarget::VerbParameter { parameter }].into(),
            ..Default::default()
        };
        plan
    };
    assert_eq!(between(&sends(0, INPUT), &sends(1, INPUT)), []);
    assert_ne!(between(&sends(0, INPUT), &sends(0, InputId(20))), []);

    // The function that computes a request is missing.
    let request = changed(|plan| request(plan).request = FunctionId(9));
    assert!(request.contains(&(Sends, "request type", Some(9))));

    // A function that calls itself is looked at once.
    let checks = |count: usize| {
        let mut plan = plan();
        plan.functions[0].calls = [FunctionId(0)].into();
        for _ in 0..count {
            let (value, meets) = (ValueId(0), ValueId(1));
            operation(&mut plan, Operation::RequireIntegrity { value, meets });
        }
        plan
    };
    let lost = (IntegrityRelaxed, "checked value", Some(9));
    assert!(between(&checks(2), &checks(1)).contains(&lost));

    let provided = |result| {
        let mut plan = plan();
        let verb = ContractVerb {
            name: name("add"),
            argument_row_type: ROW,
            result,
            caller_requirements: None,
        };
        let contract = MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: [(VERB, verb)].into(),
            allow_skip: false,
        };
        plan.interface.provides = [(InterfaceId(14), contract)].into();
        plan
    };
    assert_eq!(
        between(&provided(INT), &provided(TEXT)),
        [(Interface, "provided interface", Some(14))]
    );
}

#[test]
fn the_nodes_of_a_page_are_compared_by_what_they_send_and_receive() {
    let root = |plan: &mut ExecutablePlan| template(plan).root.clone();
    // Another place for the same button changes nothing that the page sends.
    let moved = changed(|plan| {
        let text = TemplateNode::Text { value: "x".into() };
        let children = vec![text, root(plan)];
        template(plan).root = TemplateNode::Fragment { children };
    });
    assert_eq!(moved, []);

    let removed = changed(|plan| {
        plan.views.get_mut(&VIEW).unwrap().template = None;
        plan.templates = Default::default();
    });
    assert_eq!(
        removed,
        [(Sends, "page event", Some(11)), (Reads, "view", Some(7))]
    );

    let click = |target: EventBindingTarget, argument: EventArgument| {
        let mut plan = plan();
        let TemplateNode::Element { events, .. } = &mut template(&mut plan).root else {
            unreachable!()
        };
        for event in events.values_mut() {
            event.target = target.clone();
            event.arguments = [(FIELD, argument.clone())].into();
        }
        plan
    };
    let changed_event = [(Sends, "page event", Some(11))];
    let column = |id| Binding::Column { field: FieldId(id) };
    let value = || EventArgument::Column { field: FieldId(0) };
    let targets: [fn(Binding) -> EventBindingTarget; 2] = [
        |reference| EventBindingTarget::VerbRef { reference },
        |reference| EventBindingTarget::FieldRef { reference },
    ];
    for (target, writes) in targets.into_iter().zip([false, true]) {
        let [old, new] = [0, 1].map(|id| click(target(column(id)), value()));
        assert_eq!(between(&old, &new), []);
        let query = |query| Binding::Query {
            query: QueryId(query),
            captured: [(ParameterId(0), column(query))].into_iter().collect(),
        };
        let [old, new] = [8, 9].map(|id| click(target(query(id)), value()));
        let written = writes.then_some((Writers, "page event", Some(11)));
        let found: Vec<_> = written.into_iter().chain(changed_event).collect();
        assert_eq!(between(&old, &new), found);
    }
    let handler = || EventBindingTarget::Handler { handler: HANDLER };
    let guest_row = |name: &str, collection| {
        let (name, collection) = (name.into(), FieldId(collection));
        click(handler(), EventArgument::GuestRow { name, collection })
    };
    assert_eq!(between(&guest_row("a", 0), &guest_row("a", 1)), []);
    assert_eq!(
        between(&guest_row("a", 0), &guest_row("b", 0)),
        changed_event
    );

    let frame = |ty, shape: &str| {
        let mut plan = plan();
        let file = || GuestFile {
            specifier: "guest".into(),
            path: "guest".into(),
            hash: [0; 32],
            size: 0,
            media_type: "text/plain".into(),
        };
        let binding = GuestBinding {
            kind: "read".into(),
            name: "rows".into(),
            hole: None,
            ty,
            shape: ValueShape {
                name: "rows".into(),
                kind: shape.into(),
                fields: vec![],
            },
        };
        let frame = GuestFrame {
            version: 1,
            document: file(),
            script: file(),
            assets: vec![],
            grants: vec![],
            bindings: vec![binding],
        };
        template(&mut plan).root = TemplateNode::Guest {
            frame: Box::new(frame),
            events: Default::default(),
        };
        plan
    };
    assert_eq!(between(&frame(INT, "list"), &frame(TEXT, "list")), []);
    assert_eq!(
        between(&frame(INT, "list"), &frame(INT, "text")),
        [(Sends, "guest", Some(11))]
    );
}

#[test]
fn a_type_that_refers_to_itself_ends_the_comparison() {
    let linked = |last| {
        let mut plan = plan();
        plan.types[2] = TypeDef::Row {
            fields: [(FIELD, typed(TypeId(4))), (FieldId(20), typed(last))].into(),
        };
        plan.types.push(TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        });
        plan
    };
    assert!(differences(&linked(INT), &linked(INT)).is_empty());
    let found = differences(&linked(INT), &linked(TEXT));
    assert!(found.iter().all(|d| matches!(d.kind, Interface | Sends)));
    assert!(!found.is_empty());
}

#[test]
fn numbers_that_only_one_lock_uses_are_listed() {
    let lock = |entries: &[(u32, LockScope, Option<&'static str>)]| {
        LockSnapshot::new(LINEAGE, entries.iter().copied(), BTreeMap::new()).unwrap()
    };
    let old = lock(&[
        (1, LockScope::Relation, Some("votes")),
        (2, LockScope::View, Some("main")),
        (3, LockScope::View, None),
    ]);
    let new = lock(&[
        (1, LockScope::Relation, Some("ballots")),
        (2, LockScope::View, None),
        (3, LockScope::View, None),
        (4, LockScope::View, Some("other")),
    ]);
    let number = |kind, id| Difference {
        kind,
        part: "number",
        at: Some(id),
    };
    assert_eq!(identifiers(&old, &old), BTreeSet::new());
    assert_eq!(
        identifiers(&old, &new),
        [number(IdentifierRetired, 2), number(IdentifierAdded, 4)].into()
    );
    assert_eq!(new.describe(2), Some((LockScope::View, None)));
    assert_eq!(new.describe(5), None);
}

#[test]
fn an_embedding_request_and_a_direct_embedding_name_the_same_recipient() {
    let mut demand = plan();
    let rule = RuleId(REQUEST.0);
    let mut definition = demand.rules.remove(&RULE).unwrap();
    definition.trigger = RuleTrigger::Demand { view: VIEW };
    demand.rules.insert(rule, definition);
    let bytes = TypeId(demand.types.len() as u32);
    demand.types.push(TypeDef::Bytes);
    demand.queries.get_mut(&QUERY).unwrap().parameters = [TEXT, bytes]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| Parameter {
            id: ParameterId(i as u32),
            ty,
            source: ParameterSource::Caller,
        })
        .collect();
    request(&mut demand).repeatable = true;
    let mut direct = demand.clone();
    let append = |plan: &mut ExecutablePlan, operation| {
        plan.functions[0].body.instructions.push(Instruction {
            result: None,
            operation,
        });
    };
    append(
        &mut direct,
        Operation::Embedding {
            sink: "https".into(),
            text: ValueId(0),
        },
    );
    append(
        &mut demand,
        Operation::Request {
            rule,
            arguments: vec![ValueId(0)],
            owner: None,
        },
    );
    let changed =
        |plan: &ExecutablePlan| between(&direct, plan).contains(&(Sends, "embedding", None));
    assert!(!changed(&demand));
    request(&mut demand).sink = "another".into();
    assert!(changed(&demand));
}
