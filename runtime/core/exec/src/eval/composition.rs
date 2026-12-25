//! Structural proofs used by the native member resolver.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Integrity floors observed in the map stage of a listing.
pub fn map_floors(plan: &VerifiedPlan, query: QueryId) -> BTreeSet<PolicyId> {
    let nodes = &plan.queries[&query].nodes;
    let mut policies = BTreeSet::new();
    for node in nodes {
        if let Operator::Map { function, .. } = node.operator {
            let body = &plan.functions[function.0 as usize].body;
            // A test alone withholds nothing.
            let mut tests = BTreeMap::new();
            let mut next = body.parameters.len() as u32;
            for instruction in &body.instructions {
                match instruction.operation {
                    Operation::LabelMeets { requirement, .. } => {
                        tests.insert(ValueId(next), requirement);
                    }
                    Operation::RequireIntegrity { meets, .. } => {
                        policies.extend(tests.get(&meets));
                    }
                    _ => {}
                }
                next += u32::from(instruction.result.is_some());
            }
        }
    }
    policies
}

/// Proves that a singleton output copies a specific input without any computation.
pub fn direct(plan: &VerifiedPlan, view: ViewId, field: FieldId) -> Option<InputId> {
    let q = &plan.queries[&plan.views[&view].query];
    let [node] = q.nodes.as_slice() else {
        return None;
    };
    let Operator::ApplyWithArguments {
        function,
        arguments,
        sources,
        ..
    } = &node.operator
    else {
        return None;
    };
    let [QueryArgument::Parameter { id }] = arguments.as_slice() else {
        return None;
    };
    let [parameter] = q.parameters.as_slice() else {
        return None;
    };
    let ParameterSource::Input { input } = parameter.source else {
        return None;
    };
    if !sources.is_empty() || parameter.id != *id {
        return None;
    }
    let b = &plan.functions[function.0 as usize].body;
    let [record, array] = b.instructions.as_slice() else {
        return None;
    };
    let Operation::RecordNew { fields } = &record.operation else {
        return None;
    };
    let [entry] = fields.as_slice() else {
        return None;
    };
    let Operation::ArrayNew { elements } = &array.operation else {
        return None;
    };
    (b.parameters.len() == 1
        && entry.field == field.0
        && entry.value == ValueId(0)
        && elements.as_slice() == [ValueId(1)]
        && matches!(
            b.exit,
            Exit::Return {
                value: Some(ValueId(2))
            }
        ))
    .then_some(input)
}

/// Maps demanded subfields of a record literal to the inputs copied into it.
/// Anything beyond a pair of record constructors and a singleton array must
/// use normal evaluation.
pub fn nested(plan: &VerifiedPlan, view: ViewId, field: FieldId) -> Option<BTreeMap<u32, InputId>> {
    let q = &plan.queries[&plan.views[&view].query];
    let [node] = q.nodes.as_slice() else {
        return None;
    };
    let Operator::ApplyWithArguments {
        function,
        arguments,
        sources,
        ..
    } = &node.operator
    else {
        return None;
    };
    let b = &plan.functions[function.0 as usize].body;
    let [inner, outer, array] = b.instructions.as_slice() else {
        return None;
    };
    let Operation::RecordNew { fields: children } = &inner.operation else {
        return None;
    };
    let Operation::RecordNew { fields } = &outer.operation else {
        return None;
    };
    let [entry] = fields.as_slice() else {
        return None;
    };
    let Operation::ArrayNew { elements } = &array.operation else {
        return None;
    };
    let n = b.parameters.len() as u32;
    if !sources.is_empty()
        || entry.field != field.0
        || entry.value != ValueId(n)
        || elements.as_slice() != [ValueId(n + 1)]
        || b.exit
            != (Exit::Return {
                value: Some(ValueId(n + 2)),
            })
    {
        return None;
    }
    children
        .iter()
        .map(|child| {
            let QueryArgument::Parameter { id } = arguments.get(child.value.0 as usize)? else {
                return None;
            };
            let parameter = q.parameters.iter().find(|p| p.id == *id)?;
            let ParameterSource::Input { input } = parameter.source else {
                return None;
            };
            Some((child.field, input))
        })
        .collect()
}

/// Do not deliver a whole record that still carries a deferred leaf.
pub fn complete(output: &QueryOutput) -> bool {
    let mut remaining: Vec<_> = output.rows.iter().map(|row| &row.record).collect();
    while let Some(item) = remaining.pop() {
        if matches!(*item.value, Value::Reason(_)) {
            return false;
        }
        remaining.extend(item.children());
    }
    true
}

/// Resolve a listing's single mapped instance export. Ambiguous columns or
/// multiple member reads cannot be attributed to one omission decision.
pub fn listing_export(
    plan: &VerifiedPlan,
    query: QueryId,
) -> Option<(FieldId, InterfaceId, ExportFieldId)> {
    let window = plan.interface.listing_reads.get(&query)?;
    let nodes = &plan.queries[&query].nodes;
    let Operator::Window { ref from, .. } = nodes[window.0 as usize].operator else {
        return None;
    };
    let Operator::Scan { relation } = nodes[from.node.0 as usize].operator else {
        return None;
    };
    let mut reads = nodes
        .iter()
        .filter_map(|n| {
            let Operator::Map { function, .. } = n.operator else {
                return None;
            };
            Some(&plan.functions[function.0 as usize].body.instructions)
        })
        .flatten()
        .filter_map(|i| {
            let Operation::Library { op, .. } = i.operation else {
                return None;
            };
            let (LibraryOpId::MEMBER_VALUE, ty, field) = op.member_parts()? else {
                return None;
            };
            Some((ty, field))
        });
    let (ty, field) = reads.next()?;
    if reads.next().is_some() {
        return None;
    }
    let TypeDef::Reference {
        kind: RefKind::Instance { interface },
    } = plan.types[ty.0 as usize]
    else {
        return None;
    };
    let mut columns = plan.relations[&relation]
        .fields
        .iter()
        .filter(|(_, def)| def.ty.ty == ty);
    let (&via, _) = columns.next()?;
    if columns.next().is_some() {
        return None;
    }
    Some((via, interface, field))
}
