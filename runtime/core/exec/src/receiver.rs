//! Finds where a handler takes the references to the instances it calls.

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::*;

use crate::{Datum, Reference, RowKey, Value, World};

/// A place that a handler can take an instance reference from.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Source {
    /// A field of the event.
    Event(FieldId),
    /// An input that the handler received.
    Input(InputId),
    /// A field that the handler reads.
    Field(FieldUse),
}

/// Returns every place that `handler` can take the instance it calls from.
/// The set is empty if the handler calls none.
pub fn receivers(plan: &ExecutablePlan, handler: HandlerId) -> BTreeSet<Source> {
    let handler = plan.handlers.get(&handler).filter(|def| {
        let mut sends = def.effects.sends.iter();
        sends.any(|send| matches!(send, EventTarget::Member { .. }))
    });
    handler.map_or_else(BTreeSet::new, |def| references(plan, def))
}

/// The places that a handler can take an instance reference from.
pub(crate) fn references(plan: &ExecutablePlan, def: &HandlerDef) -> BTreeSet<Source> {
    let reads = &def.effects.reads;
    let events = match plan.types.get(def.argument_row_type.0 as usize) {
        Some(TypeDef::Row { fields }) => Some(fields),
        _ => None,
    };
    let events = events
        .into_iter()
        .flat_map(|fields| fields.iter())
        .filter(|(_, field)| is_instance(plan, field.ty))
        .map(|(&field, _)| Source::Event(field));
    let used = used_inputs(plan, def).unwrap_or_else(|| def.state.values().copied().collect());
    let inputs = used
        .into_iter()
        .chain(reads.inputs.iter().copied())
        .filter(|input| {
            let input = plan.inputs.get(input);
            input.is_some_and(|input| is_instance(plan, input.ty))
        })
        .map(Source::Input);
    let columns = reads
        .through_parameters
        .iter()
        .filter_map(|(parameter, fields)| {
            let &input = def.state.get(parameter)?;
            let relation = &plan.relations[&written_field(plan, input)?.relation];
            fields
                .iter()
                .any(|&field| holds_instance(relation, field, plan))
                .then_some(Source::Input(input))
        });
    let fields = reads
        .fields
        .iter()
        .filter(|field| {
            let relation = plan.relations.get(&field.relation);
            relation.is_some_and(|relation| holds_instance(relation, field.field, plan))
        })
        .cloned()
        .map(Source::Field);
    events.chain(inputs).chain(columns).chain(fields).collect()
}

/// The instances that `handler` can call with the event and the captured values
/// in `args`. Returns nothing if `world` does not show all of them, or if the
/// handler can take a reference from a list, from a row that the event does not
/// name, or from another instance.
pub(crate) fn callable(
    plan: &ExecutablePlan,
    handler: HandlerId,
    args: &[Datum],
    world: &World,
) -> Option<Vec<[u8; 32]>> {
    let def = &plan.handlers[&handler];
    let reads = &def.effects.reads;
    let used = used_inputs(plan, def)?;
    let lists = |input: &InputId| {
        let listed = |kind: &RefKind| {
            !matches!(
                kind,
                RefKind::Instance { .. } | RefKind::Writable { .. } | RefKind::Verb { .. }
            )
        };
        holds(plan, plan.inputs[input].ty, listed)
    };
    if !reads.relations.is_empty()
        || !reads.queries.is_empty()
        || used.iter().any(lists)
        || exports_instance(plan, def)
    {
        return None;
    }
    let mut found: Vec<_> = args.iter().flat_map(Datum::instances).collect();
    let mut rows = vec![];
    args.iter().for_each(|value| named_rows(value, &mut rows));
    let mut add = |row: &RowKey, field: &FieldId| {
        let named = world.rows.get(row)?.fields.get(field)?.instances();
        let known = !named.is_empty();
        found.extend(named);
        known.then_some(())
    };
    for source in references(plan, def) {
        match source {
            Source::Event(_) => {}
            Source::Input(input) => {
                let (row, field) = world.inputs.get(&input)?;
                add(row, field)?;
            }
            Source::Field(field) => {
                // Only the event names a row whose fields the handler reads.
                let mut named = rows.iter().filter(|row| row.relation == field.relation);
                add(named.next()?, &field.field)?;
                named.try_for_each(|row| add(row, &field.field))?;
            }
        }
    }
    Some(found.into_iter().map(|id| *id.as_bytes()).collect())
}

/// Whether the handler can read an instance reference from an export of an
/// instance.
fn exports_instance(plan: &ExecutablePlan, def: &HandlerDef) -> bool {
    let mut found = false;
    let body = &plan.functions[def.function.0 as usize].body;
    body.operations(&mut |operation| {
        let Operation::Library { op, .. } = operation else {
            return;
        };
        let Some((_, receiver, export)) = op.member_parts() else {
            return;
        };
        let contract = match plan.types.get(receiver.0 as usize) {
            Some(TypeDef::Reference {
                kind: RefKind::Instance { interface },
            }) => plan.interface.requires.get(interface),
            _ => None,
        };
        // A result that is not a declared output counts as one that can.
        let output = contract.and_then(|contract| contract.outputs.get(&export));
        found |= output.is_none_or(|output| is_instance(plan, output.ty.ty));
    });
    found
}

/// The rows that a value names, at any depth.
fn named_rows(value: &Datum, rows: &mut Vec<RowKey>) {
    if let Value::Reference(Reference::Row(row)) = &*value.value {
        rows.push(row.clone());
    }
    value.children().for_each(|child| named_rows(child, rows));
}

/// The field that an input names a writable reference to.
pub(crate) fn written_field(plan: &ExecutablePlan, input: InputId) -> Option<FieldUse> {
    let ty = plan.inputs.get(&input)?.ty;
    let TypeDef::Reference {
        kind: RefKind::Writable { row_type, field },
    } = plan.types.get(ty.0 as usize)?
    else {
        return None;
    };
    let mut relations = plan.relations.iter();
    let (&relation, _) = relations.find(|(_, relation)| relation.row_type == *row_type)?;
    Some(FieldUse {
        relation,
        field: *field,
    })
}

fn holds_instance(relation: &RelationDef, field: FieldId, plan: &ExecutablePlan) -> bool {
    let field = relation.fields.get(&field);
    field.is_some_and(|field| is_instance(plan, field.ty.ty))
}

/// Whether a value of this type can hold an instance reference.
fn is_instance(plan: &ExecutablePlan, ty: TypeId) -> bool {
    holds(plan, ty, |kind| matches!(kind, RefKind::Instance { .. }))
}

/// Whether a value of this type can hold a reference that meets `test`.
fn holds(plan: &ExecutablePlan, ty: TypeId, test: impl Fn(&RefKind) -> bool) -> bool {
    let mut pending = vec![ty];
    let mut seen = BTreeSet::new();
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match plan.types.get(ty.0 as usize) {
            Some(TypeDef::Reference { kind }) if test(kind) => return true,
            Some(
                TypeDef::Optional { value }
                | TypeDef::Available { value }
                | TypeDef::Map { value, .. }
                | TypeDef::Array { element: value }
                | TypeDef::Set { element: value },
            ) => pending.push(*value),
            Some(TypeDef::Record { fields }) => pending.extend(fields.values().map(|f| f.ty)),
            Some(TypeDef::Union { cases }) => pending.extend(cases.values().copied()),
            _ => {}
        }
    }
    false
}

/// The state inputs whose values the handler's body uses.
pub(crate) fn used_inputs(plan: &ExecutablePlan, def: &HandlerDef) -> Option<Vec<InputId>> {
    let function = plan.functions.get(def.function.0 as usize)?;
    let used = function.body.used_values();
    Some(
        def.state
            .iter()
            .filter(|(parameter, _)| used.contains(&ValueId(parameter.0)))
            .map(|(_, &input)| input)
            .collect(),
    )
}
