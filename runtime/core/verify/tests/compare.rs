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
        compare::{Difference, Kind, differences, identifiers},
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
    assert_eq!(parts, [(Code, "functions"), (Code, "page")]);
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
    // A use holds its bindings where it repeats for each row, and the page
    // holds them where the pattern is mounted once.
    let in_use = |binding: &Binding| {
        let mut plan = plan();
        let bindings = [(INPUT, binding.clone())].into();
        plan.sub_plans.insert(CHILD, child(bindings));
        plan
    };
    let in_page = |binding: &Binding| {
        let mut plan = plan();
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
        assert_eq!(
            kinds(given(FIELD, FieldId(0)), given(FieldId(20), FieldId(0))),
            moved
        );
        assert_eq!(kinds(verb(HANDLER, 0), verb(HandlerId(20), 0)), moved);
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
    let found = between(&in_use(&column(FIELD)), &plan());
    assert_eq!(found, [(Reads, "embedded pattern", Some(13))]);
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
    let trusted = sink(SinkClass::Trusted { policy: OTHER });
    relaxes(MORE_EVIDENCE, "page sink", 11, trusted);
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
            (Writers, "floor", Some(2))
        ]
    );
    assert_eq!(
        changed(|plan| handler(plan).effects.removes = [RELATION].into()),
        [(Writers, "handler", Some(5))]
    );
    assert_eq!(
        changed(|plan| handler(plan).effects.writes_through_parameters.clear()),
        [(Writers, "handler", Some(5))]
    );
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
        [(Writers, "owner", Some(1))]
    );
    assert_eq!(
        changed(|plan| relation(plan).kind = RowKind::Statement { subject: FIELD }),
        [(Writers, "statement", Some(1))]
    );
    let holes = || [(HoleId(0), INPUT)].into_iter().collect();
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
