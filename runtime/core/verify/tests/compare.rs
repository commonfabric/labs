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

/// Lists the differences that `change` makes.
fn changed(change: impl FnOnce(&mut ExecutablePlan)) -> Vec<(Kind, &'static str, Option<u32>)> {
    let (old, mut new) = (plan(), plan());
    change(&mut new);
    let found = differences(&old, &new);
    found.into_iter().map(|d| (d.kind, d.part, d.at)).collect()
}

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

fn template(plan: &mut ExecutablePlan) -> &mut TemplateDef {
    plan.templates.get_mut(&TEMPLATE).unwrap()
}

#[test]
fn positions_of_types_constants_and_functions_are_no_difference() {
    assert_eq!(changed(|_| ()), []);
    // Every table that is numbered by position gets a new first entry.
    let renumbered = changed(|plan| {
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
    });
    assert_eq!(renumbered, [(Code, "plan", None)]);
}

#[test]
fn a_child_with_a_new_hash_is_no_difference_of_its_parent() {
    let with_child = |hash| {
        let mut plan = plan();
        plan.sub_plans.insert(
            SubPlanUseId(13),
            SubPlanUse {
                site: SiteId([0; 32]),
                target: SubPlanTarget::Plan {
                    hash: PlanHash([hash; 32]),
                },
                bindings: Default::default(),
                mode: SubPlanMode::Once,
            },
        );
        plan
    };
    assert!(differences(&with_child(1), &with_child(2)).is_empty());
}

#[test]
fn an_embedded_pattern_that_receives_other_data_is_listed() {
    let with_binding = |binding| {
        let mut plan = plan();
        plan.sub_plans.insert(
            SubPlanUseId(13),
            SubPlanUse {
                site: SiteId([0; 32]),
                target: SubPlanTarget::Reference {
                    interface: InterfaceId(14),
                },
                bindings: [(INPUT, binding)].into(),
                mode: SubPlanMode::Once,
            },
        );
        plan
    };
    let kinds = |old: Binding, new: Binding| {
        let found = differences(&with_binding(old), &with_binding(new));
        let found = found.into_iter().map(|d| (d.kind, d.part, d.at));
        found.collect::<Vec<_>>()
    };
    let column = |field| Binding::Column { field };
    let verb = |parameter| Binding::Verb {
        handler: HANDLER,
        state: [(ParameterId(parameter), column(FIELD))]
            .into_iter()
            .collect(),
    };
    let moved = [(Reads, "embedded pattern", Some(13))];
    assert_eq!(kinds(column(FIELD), column(FieldId(20))), moved);
    assert_eq!(kinds(column(FIELD), Binding::Input { input: INPUT }), moved);
    assert_eq!(kinds(verb(0), verb(1)), [(Code, "plan", None)]);
    let compute = |id| Binding::Compute {
        function: FunctionId(id),
    };
    assert_eq!(kinds(compute(0), compute(1)), [(Code, "plan", None)]);
    let found = differences(&with_binding(column(FIELD)), &plan());
    assert!(found.iter().any(|d| d.part == "embedded pattern"));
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
    assert_eq!(
        floor(evidence("cy")),
        [ConfidentialityRelaxed, IntegrityTightened]
    );
    // A view with no declared label shows what its reads allow.
    let dropped = changed(|plan| plan.views.get_mut(&VIEW).unwrap().label = LabelExpr::Dynamic);
    assert_eq!(dropped, [(ConfidentialityRelaxed, "view", Some(7))]);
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
    // Requirements of a field, a caller and a gesture.
    assert_eq!(
        changed(|plan| field(plan).floor = None),
        [(ConfidentialityRelaxed, "floor", Some(2))]
    );
    assert_eq!(
        changed(|plan| field(plan).ty.requires_integrity = Some(OTHER)),
        [(IntegrityTightened, "field type", Some(2))]
    );
    assert_eq!(
        changed(|plan| verb(plan).caller_requirements = None),
        [(IntegrityRelaxed, "caller", Some(6))]
    );
    assert_eq!(
        changed(|plan| plan.interface.reviewed_writers = Default::default()),
        [(IntegrityRelaxed, "gesture", Some(5))]
    );
    assert_eq!(
        changed(|plan| plan.interface.sender_handlers = [HANDLER].into_iter().collect()),
        [(IntegrityRelaxed, "sender role", Some(5))]
    );
    assert_eq!(
        changed(|plan| plan.relations.get_mut(&RELATION).unwrap().allow_skip = true),
        [(ConfidentialityRelaxed, "skipped rows", Some(1))]
    );
    assert_eq!(
        changed(|plan| plan.queries.get_mut(&QUERY).unwrap().row_set_mode = RowSetMode::Skip),
        [(ConfidentialityRelaxed, "skipped rows", Some(8))]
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
        [(Code, "plan", None)]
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

    // A rule of a policy, and a read that asks to leave out withheld rows.
    let rules = |plan: &mut ExecutablePlan| {
        let policy = ModulePolicy {
            module: [1; 32],
            symbol: "rules".into(),
            rules: vec![],
        };
        plan.interface.module_policies = [([2; 32], policy)].into_iter().collect();
    };
    assert_eq!(
        changed(rules),
        [(ConfidentialityRelaxed, "exchange rule", None)]
    );
    let transformation = |plan: &mut ExecutablePlan| {
        let transformation = Transformation {
            module: [1; 32],
            symbol: "summary".into(),
            binding: [2; 32],
        };
        let all = [(FunctionId(0), transformation)];
        plan.interface.transformations = all.into_iter().collect();
    };
    assert_eq!(
        changed(transformation),
        [(ConfidentialityRelaxed, "exchange rule", None)]
    );
    assert_eq!(
        changed(|plan| {
            let reads = [(QUERY, NodeId(0))];
            plan.interface.listing_reads = reads.into_iter().collect();
        }),
        [(ConfidentialityRelaxed, "skipped rows", Some(8))]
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
