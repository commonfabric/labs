//! Checks runtime values against verified input types at execution boundaries.

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::LabelDictionary;

use crate::{Datum, Reference, Refusal, Value};

pub(super) const MAX_INPUT_NODES: usize = 65_536;

pub(crate) fn check(plan: &ExecutablePlan, ty: TypeId, value: &Datum) -> Result<(), Refusal> {
    check_bound(plan, ty, value, None, false)
}

/// Returns the content of an optional field that a pattern computed as `Some`.
/// A type that has a tag of its own keeps it, since that tag is part of the
/// value.
pub(crate) fn content<'a>(
    plan: &ExecutablePlan,
    field: &FieldType,
    value: &'a Datum,
) -> Option<&'a Datum> {
    let Value::Some(content) = &*value.value else {
        return None;
    };
    let tagged = matches!(
        plan.types[field.ty.0 as usize],
        TypeDef::Optional { .. } | TypeDef::Available { .. }
    );
    (field.optional && !tagged).then_some(content)
}

/// As `content`. The label of the field's presence moves to the value.
pub(crate) fn present(
    plan: &ExecutablePlan,
    field: &FieldType,
    value: &Datum,
    labels: &mut LabelDictionary,
) -> Result<Option<Datum>, Refusal> {
    content(plan, field, value)
        .map(|content| {
            let content = value.project(content, labels);
            let mut content = content.map_err(|_| Refusal::Refused)?;
            content.label = crate::cfc::observe(labels, &content.label, &value.label)?;
            Ok(content)
        })
        .transpose()
}

/// Gives an optional field of an event the value itself. A row that a query
/// or a call computed can still hold it as `Some`.
pub(crate) fn event(
    plan: &ExecutablePlan,
    row: TypeId,
    event: &mut Datum,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let (Some(TypeDef::Row { fields }), Value::Record(values)) =
        (plan.types.get(row.0 as usize), &*event.value)
    else {
        return Ok(());
    };
    let mut changed = Vec::new();
    for (id, field) in fields {
        if let Some(value) = values.get(&id.0)
            && let Some(value) = present(plan, field, value, labels)?
        {
            changed.push((id.0, value));
        }
    }
    if !changed.is_empty() {
        let mut values = values.clone();
        values.extend(changed);
        let values = Datum::new(Value::Record(values), event.label.clone());
        *event = event.with_data(values);
    }
    Ok(())
}

/// With `isolated`, a failure passes in place of a value of any type. Only the
/// read of a view may set it, since each use of the value then fails too.
pub(super) fn check_bound(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &Datum,
    world: Option<&crate::World>,
    isolated: bool,
) -> Result<(), Refusal> {
    let mut nodes = MAX_INPUT_NODES;
    if matches(plan, ty, value, 0, &mut nodes, world, isolated) {
        Ok(())
    } else {
        Err(Refusal::InvalidInput)
    }
}

fn matches(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &Datum,
    depth: usize,
    nodes: &mut usize,
    world: Option<&crate::World>,
    isolated: bool,
) -> bool {
    if depth >= 32 || *nodes == 0 {
        return false;
    }
    *nodes -= 1;
    if isolated && value.failed() {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(*value.value, Value::Reason(UnavailableReason::Refused))
        && world.is_some_and(|w| {
            w.deferred
                .iter()
                .any(|(id, leaf)| *id == ty && std::rc::Rc::ptr_eq(&leaf.value, &value.value))
        })
    {
        return true;
    }
    let Some(ty) = plan.types.get(ty.0 as usize) else {
        return false;
    };
    let mut child = |ty, value: &Datum| matches(plan, ty, value, depth + 1, nodes, world, isolated);
    let mut field = |ty: &FieldType, datum: Option<&Datum>| match datum {
        Some(value) if *value.value != Value::Undefined => child(ty.ty, value),
        Some(value) => ty.optional || child(ty.ty, value),
        None => ty.optional,
    };
    match (ty, &*value.value) {
        (TypeDef::String, Value::Text(text)) => text.fits_value_limit(),
        (TypeDef::Unit, Value::Undefined)
        | (TypeDef::Bool, Value::Bool(_))
        | (TypeDef::Number, Value::Number(_))
        | (TypeDef::Int, Value::Int(_))
        | (TypeDef::Bytes, Value::Bytes(_))
        | (TypeDef::Opaque, Value::Opaque(_))
        | (TypeDef::Blob, Value::Blob(_) | Value::Upload(_))
        | (TypeDef::Principal, Value::Principal(_))
        | (TypeDef::Time, Value::Time(_))
        | (TypeDef::Date, Value::Date(_))
        | (TypeDef::UnavailableReason | TypeDef::Available { .. }, Value::Reason(_))
        | (TypeDef::Optional { .. }, Value::Undefined)
        | (TypeDef::Null, Value::Null) => true,
        (TypeDef::Optional { value }, Value::Some(payload))
        | (TypeDef::Available { value }, Value::Some(payload)) => child(*value, payload),
        (TypeDef::Decimal { scale: l }, Value::Decimal { scale: r, .. }) => l == r,
        (TypeDef::Enum { cases }, Value::Enum(tag)) => cases.contains_key(tag),
        (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
            cases.get(tag).is_some_and(|ty| child(*ty, payload))
        }
        (TypeDef::Array { element }, Value::Array(values))
        | (TypeDef::Set { element }, Value::Set(values)) => {
            values.iter().all(|value| child(*element, value))
        }
        (TypeDef::Map { key, value }, Value::Map(entries)) => entries
            .iter()
            .all(|(k, v)| child(*key, k) && child(*value, v)),
        (TypeDef::Row { fields }, Value::Record(values)) => {
            values.keys().all(|id| fields.contains_key(&FieldId(*id)))
                && fields.iter().all(|(id, ty)| field(ty, values.get(&id.0)))
        }
        (TypeDef::Record { fields }, Value::Record(values)) => {
            values.keys().all(|id| fields.contains_key(id))
                && fields.iter().all(|(id, ty)| field(ty, values.get(id)))
        }
        (
            TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            },
            Value::Reference(Reference::Row(row)),
        ) => plan
            .relations
            .get(&row.relation)
            .is_some_and(|def| def.row_type == *row_type),
        (
            TypeDef::Reference {
                kind: RefKind::FieldRef { row_type, field } | RefKind::Writable { row_type, field },
            },
            Value::Reference(Reference::Field {
                row,
                field: actual,
                writable,
            }),
        ) => {
            (!matches!(
                ty,
                TypeDef::Reference {
                    kind: RefKind::Writable { .. }
                }
            ) || *writable)
                && field == actual
                && plan
                    .relations
                    .get(&row.relation)
                    .is_some_and(|def| def.row_type == *row_type)
        }
        (
            TypeDef::Reference {
                kind: RefKind::PatternRef { interface },
            },
            Value::Reference(Reference::Pattern { use_id, .. }),
        ) => {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(v) = world.and_then(|w| w.configured.get(&(*interface, *use_id))) {
                return v == value;
            }
            let _ = (world, interface);
            plan.sub_plans.contains_key(use_id)
        }
        (TypeDef::Reference { kind }, Value::Reference(Reference::Handle(_))) => matches!(
            kind,
            RefKind::Collection { .. }
                | RefKind::Output { .. }
                | RefKind::Query { .. }
                | RefKind::Members { .. }
                | RefKind::PerRowRef { .. }
                | RefKind::Verb { .. }
                | RefKind::Instance { .. }
        ),
        (
            TypeDef::Vector {
                source: VectorSource::Numbers,
            },
            Value::Vector {
                origin: VectorOrigin::Numbers,
                ..
            },
        )
        | (
            TypeDef::Vector {
                source: VectorSource::Effect { .. },
            },
            Value::Vector {
                origin: VectorOrigin::Model { .. },
                ..
            },
        ) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{IntegrityAtom, Label};

    // A value that a pattern selected is no longer the work of its author.
    #[test]
    fn an_optional_field_of_an_event_drops_the_authorship_of_a_selected_value() {
        let mut plan = crate::browser_fixture::fixture();
        let text = TypeId(plan.types.len() as u32);
        let field = FieldType {
            ty: text,
            optional: true,
            requires_integrity: None,
        };
        plan.types.push(TypeDef::String);
        let row = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Row {
            fields: [(FieldId(0), field)].into(),
        });
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let authored = Label {
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: "alice".into(),
                message_id: None,
            }],
            ..Default::default()
        };
        let authored = labels.intern(authored).unwrap();
        let text = |label: &_| Datum::new(Value::Text("a".into()), label.clone());
        for (select_event, select_field, expected) in [
            (false, false, &authored),
            (false, true, &public),
            (true, false, &public),
        ] {
            let mut value = Datum::new(Value::Some(text(&authored)), public.clone());
            if select_field {
                value.strip_authorship(&mut labels).unwrap();
            }
            let mut sent = Datum::new(Value::Record([(0, value)].into()), public.clone());
            if select_event {
                sent.strip_authorship(&mut labels).unwrap();
            }
            event(&plan, row, &mut sent, &mut labels).unwrap();
            let Value::Record(fields) = &*sent.value else {
                panic!("expected an event")
            };
            let read = sent.project(&fields[&0], &mut labels).unwrap();
            assert_eq!(read, text(expected));
        }
    }
}
