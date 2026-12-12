//! Restrict cold reads of a filtered reference join to its candidate rows.
//! The ordinary evaluator still runs the predicate, window and projection.

use super::*;

/// Recognize a leading `reference.numericField === input`, optionally
/// followed by a short-circuit conjunction. The false arm must yield false
/// without observing any further input.
fn join(plan: &ExecutablePlan, query: &QueryDef) -> Option<(FieldUse, FieldUse, InputId)> {
    let [scan, filter, rest @ ..] = query.nodes.as_slice() else {
        return None;
    };
    let Operator::Scan { relation } = scan.operator else {
        return None;
    };
    let Operator::Project {
        arguments,
        function,
        filter: true,
        sources,
        ..
    } = &filter.operator
    else {
        return None;
    };
    let [QueryArgument::Parameter { id }] = arguments.as_slice() else {
        return None;
    };
    let ParameterSource::Input { input } = query.parameters.iter().find(|p| p.id == *id)?.source
    else {
        return None;
    };
    if !sources.is_empty()
        || query.row_set_mode != RowSetMode::Strict
        || !query.guards.is_empty()
        || query.output.node.0 == 0
        || rest.iter().enumerate().any(|(i, n)| match &n.operator {
            Operator::Project { from, sources, .. } => {
                !sources.is_empty() || from.node.0 as usize != i + 1
            }
            Operator::Window { from, .. } => from.node.0 as usize != i + 1,
            _ => true,
        })
    {
        return None;
    }
    let body = &plan.functions[function.0 as usize].body;
    let [a, b, c, d, e, tail @ ..] = body.instructions.as_slice() else {
        return None;
    };
    let (
        Operation::RowResolve {
            row: ValueId(1),
            relation: r,
        },
        Operation::RowGet {
            row: ValueId(2),
            field: reference,
        },
        Operation::RowResolve {
            row: ValueId(3),
            relation: target,
        },
        Operation::RowGet {
            row: ValueId(4),
            field: number,
        },
        Operation::NumberCompare {
            op: Comparison::Equal,
            left: ValueId(5),
            right: ValueId(0),
        },
    ) = (
        &a.operation,
        &b.operation,
        &c.operation,
        &d.operation,
        &e.operation,
    )
    else {
        return None;
    };
    if *r != relation || target == r {
        return None;
    }
    let result = match tail {
        [] => 6,
        [step]
            if matches!(&step.operation,Operation::If{condition:ValueId(6),no,..}
            if no.body.instructions.is_empty() && matches!(no.body.exit,Exit::Yield{value:Some(value)} if no.arguments.get(value.0 as usize)==Some(&ValueId(6)))) =>
        {
            7
        }
        _ => return None,
    };
    if body.exit
        != (Exit::Return {
            value: Some(ValueId(result)),
        })
    {
        return None;
    }
    Some((
        FieldUse {
            relation,
            field: *reference,
        },
        FieldUse {
            relation: *target,
            field: *number,
        },
        input,
    ))
}

fn public(plan: &ExecutablePlan, field: &FieldUse) -> bool {
    let def = &plan.relations[&field.relation];
    let column = &def.fields[&field.field];
    def.scope == Scope::PerSpace
        && def.policies.existence.is_none()
        && def.policies.declared_floor.is_none()
        && column.floor.is_none()
        && column.ty.requires_integrity.is_none()
        && !column.ty.optional
}

/// Only narrow a relation with a single consumer. Restrict the optimization
/// to public, total predicates. Missing targets and class overrides take
/// the general path, preserving their refusals and observation labels.
pub(super) fn cold(
    plan: &ExecutablePlan,
    demand: &Demand,
    policy: &BrowserPolicy,
    root: &image::Root,
) -> Worlds {
    let mut worlds = Worlds::default();
    for &view in &demand.remote {
        let q = &plan.queries[&plan.views[&view].query];
        let Some((source, target, input)) = join(plan, q) else {
            continue;
        };
        let rel = source.relation;
        let Some(control) = policy.inputs.get(&input) else {
            continue;
        };
        let owner = &plan.relations[&control.relation];
        if owner.scope != Scope::PerSession
            || demand.controls.contains_key(control)
            || !public(plan, &source)
            || !public(plan, &target)
            || demand.relations.contains(&rel)
            || demand.mounted.iter().any(|v| {
                *v != view
                    && plan.views[v].inputs.iter().any(|i| match i {
                        ViewInput::Relation { relation }
                        | ViewInput::BindingRelation { relation, .. } => *relation == rel,
                        ViewInput::ThroughField { field, target } => {
                            field.relation == rel || *target == rel
                        }
                        ViewInput::View { .. } => true,
                        _ => false,
                    })
            })
        {
            continue;
        }
        let Some(default) = owner.fields[&control.field].default else {
            continue;
        };
        let Constant::Value {
            value: Literal::Number { value },
            ..
        } = &plan.constants[default.0 as usize]
        else {
            continue;
        };
        let Some(edges) = root.relation(key(plan, rel)) else {
            continue;
        };
        let Some(rows) = root.relation(key(plan, target.relation)) else {
            continue;
        };
        let read = |image: &image::RelationImage, slot: image::Slot, field: u32| {
            let labels = image.row_labels(slot)?;
            if labels.existence != 0
                || image.field_label(slot, field).unwrap_or(labels.derived) != 0
                || image.reference_labels(slot, field).is_some()
            {
                return None;
            }
            image.field(slot, field)
        };
        let mut selected = vec![];
        let mut targets = BTreeSet::new();
        let safe = edges.slots().all(|slot| {
            let Some(Stored::Ref(id)) = read(edges, slot, source.field.0) else {
                return false;
            };
            let Some(to) = rows.slot(&id) else {
                return false;
            };
            let Some(Stored::Number(n)) = read(rows, to, target.field.0) else {
                return false;
            };
            targets.insert(id);
            if f64::from_bits(n) == f64::from_bits(value.bits()) {
                selected.push(slot)
            }
            true
        });
        if safe {
            worlds.candidates.insert(rel, selected);
            worlds
                .targets
                .extend(targets.into_iter().map(|id| (target.relation, id)));
        }
    }
    worlds
}
