//! Common typed relations, exports and insertion verbs for the workload plans.

use crate::PlanBuilder;
use commonfabric_core_ir::plan::*;

pub(crate) fn builder(lineage: u8) -> PlanBuilder {
    let mut b = PlanBuilder::new(LineageId([lineage; 32]));
    b.plan.header.execution_profile = commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
    b
}

fn name(s: &str) -> ExportName {
    ExportName {
        current: s.into(),
        former: Default::default(),
    }
}

/// Field positions are permanent IDs in these closed workload schemas.
pub(crate) fn table(
    b: &mut PlanBuilder,
    id: u32,
    title: &str,
    scope: Scope,
    columns: &[(&str, TypeDef)],
    indexes: &[&[u32]],
) {
    let relation = RelationId(id);
    let types = columns
        .iter()
        .enumerate()
        .map(|(i, (_, ty))| {
            (
                FieldId(i as u32),
                FieldType {
                    ty: b.ty(ty.clone()),
                    optional: false,
                    requires_integrity: None,
                },
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let row_type = b.ty(TypeDef::Row {
        fields: types.clone(),
    });
    let fields = types
        .iter()
        .map(|(&field, ty)| {
            (
                field,
                FieldDef {
                    ty: ty.clone(),
                    storage: StorageClass::Packed,
                    nested_path: None,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )
        })
        .collect();
    let indexes = indexes
        .iter()
        .enumerate()
        .map(|(i, fields)| {
            let keys = fields
                .iter()
                .map(|&f| OrderColumn::Field { field: FieldId(f) })
                .chain([OrderColumn::RowIdentity])
                .map(|column| OrderKey {
                    column,
                    direction: Direction::Ascending,
                })
                .collect();
            (SearchIndexId(i as u32), IndexDef::Ordered { keys })
        })
        .collect();
    b.plan.relations.insert(
        relation,
        RelationDef {
            row_type,
            kind: RowKind::Record,
            scope,
            fields,
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes,
            source: RelationSource::Stored,
        },
    );
    let query = QueryId(id);
    let inputs = std::collections::BTreeSet::from([ViewInput::Relation { relation }]);
    b.plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type,
                operator: Operator::Scan { relation },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type,
            },
            viewer_dependent: false,
            inputs: inputs.clone(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    b.plan.views.insert(
        ViewId(id),
        ViewDef {
            query,
            row_type,
            demand: Demand::Cold,
            inputs,
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
    if scope == Scope::PerSpace {
        b.plan.interface.outputs.insert(
            ViewId(id),
            ExportOutput {
                name: name(title),
                row_type,
                label: LabelExpr::Dynamic,
                fields: types
                    .into_iter()
                    .map(|(field, ty)| {
                        (
                            ExportFieldId(field.0),
                            ExportField {
                                name: name(columns[field.0 as usize].0),
                                field,
                                ty,
                            },
                        )
                    })
                    .collect(),
            },
        );
    }
}

pub(crate) fn insert(b: &mut PlanBuilder, id: u32, verb: &str) {
    let relation = RelationId(id);
    let row = b.plan.relations[&relation].row_type;
    let result = b.ty(TypeDef::Unit);
    let reference = b.ty(TypeDef::Reference {
        kind: RefKind::RowRef { row_type: row },
    });
    let signature = b.ty(TypeDef::Signature {
        parameters: vec![row],
        result,
    });
    let effects = EffectSummary {
        creates: [relation].into(),
        ..Default::default()
    };
    let function = b.function(Function {
        signature,
        kind: FunctionKind::Handler,
        locals: vec![],
        calls: Default::default(),
        effects: effects.clone(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters: vec![row],
            result: None,
            instructions: vec![Instruction {
                result: Some(reference),
                operation: Operation::RowCreate {
                    relation,
                    site: SiteId([id as u8 + 1; 32]),
                    record: ValueId(0),
                },
            }],
            exit: Exit::Return { value: None },
        },
    });
    let handler = HandlerId(id);
    b.plan.handlers.insert(
        handler,
        HandlerDef {
            function,
            argument_row_type: row,
            result,
            state: Default::default(),
            exported_verb: Some(VerbId(id)),
            bound: false,
            effects: effects.clone(),
        },
    );
    b.plan.interface.verbs.insert(
        VerbId(id),
        ExportVerb {
            name: name(verb),
            handler,
            argument_row_type: row,
            result,
            effects,
            caller_requirements: None,
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        },
    );
}

/// Declares the selection and total order used for interface and message windows.
pub(crate) fn window(b: &mut PlanBuilder, id: u32, predicate: u32, order: u32, descending: bool) {
    let relation = RelationId(0);
    let def = &b.plan.relations[&relation];
    let row_type = def.row_type;
    let field = FieldId(predicate);
    let arg = def.fields[&field].ty.ty;
    let bool_ty = b.ty(TypeDef::Bool);
    let int = b.ty(TypeDef::Int);
    let parameters = vec![arg, row_type];
    let signature = b.ty(TypeDef::Signature {
        parameters: parameters.clone(),
        result: bool_ty,
    });
    let mut effects = EffectSummary::default();
    effects.reads.relations.insert(relation);
    effects.reads.fields.insert(FieldUse { relation, field });
    let left = ValueId(2);
    let right = ValueId(0);
    let compare = if arg == bool_ty {
        Operation::BoolEq { left, right }
    } else {
        Operation::IntCompare {
            op: Comparison::Equal,
            left,
            right,
        }
    };
    let function = b.function(Function {
        signature,
        kind: FunctionKind::Pure,
        locals: vec![],
        calls: Default::default(),
        effects,
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters,
            result: None,
            instructions: vec![
                Instruction {
                    result: Some(arg),
                    operation: Operation::RowGet {
                        row: ValueId(1),
                        field,
                    },
                },
                Instruction {
                    result: Some(bool_ty),
                    operation: compare,
                },
            ],
            exit: Exit::Return {
                value: Some(ValueId(3)),
            },
        },
    });
    let edge = |n| QueryEdge {
        node: NodeId(n),
        row_type,
    };
    let mut query = b.plan.queries[&QueryId(0)].clone();
    query.parameters = [arg, int]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| Parameter {
            id: ParameterId(i as u32),
            ty,
            source: ParameterSource::Caller,
        })
        .collect();
    query.nodes.push(QueryNode {
        row_type,
        operator: Operator::Project {
            from: edge(0),
            sources: vec![],
            arguments: vec![QueryArgument::Parameter { id: ParameterId(0) }],
            function,
            filter: true,
            first: false,
        },
    });
    query.nodes.push(QueryNode {
        row_type,
        operator: Operator::Window {
            from: edge(1),
            spec: Window {
                order: vec![
                    OrderKey {
                        column: OrderColumn::Field {
                            field: FieldId(order),
                        },
                        direction: if descending {
                            Direction::Descending
                        } else {
                            Direction::Ascending
                        },
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Parameter { id: ParameterId(1) },
            },
        },
    });
    query.output = edge(2);
    query.identity = ElementIdentity::Untraced;
    let mut view = b.plan.views[&ViewId(0)].clone();
    view.query = QueryId(id);
    view.inputs
        .extend([ViewInput::PolicyPosition, ViewInput::GrantPosition]);
    view.inputs
        .extend(
            b.plan.relations[&relation]
                .fields
                .keys()
                .map(|&field| ViewInput::Override {
                    field: FieldUse { relation, field },
                }),
        );
    b.plan.views.insert(ViewId(id), view);
    b.plan.queries.insert(QueryId(id), query);
}

/// Private data has a confidentiality floor even on a direct relation read.
pub(crate) fn private(b: &mut PlanBuilder, relations: &[u32], owner: Option<&str>) {
    let parameter = owner.map_or(
        AtomParameter::Context {
            value: ContextValue::Principal,
        },
        |s| AtomParameter::Principal { value: s.into() },
    );
    let atom = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![parameter],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let clauses = [PolicyClause {
        alternatives: [atom].into(),
    }]
    .into();
    let policy = PolicyId(0);
    b.plan.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality { clauses },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    for &id in relations {
        let def = b.plan.relations.get_mut(&RelationId(id)).unwrap();
        def.policies.existence = Some(policy);
        def.policies.declared_floor = Some(policy);
        def.policies.write_ceiling = Some(policy);
    }
}
