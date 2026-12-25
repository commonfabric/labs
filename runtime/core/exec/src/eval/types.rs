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

/// The inputs of a part that are `undefined` where the page leaves them out. A
/// wish, a member of an instance and a field that the part keeps for its viewer
/// have a value from elsewhere. An input that is left out holds no value that
/// could need evidence, so this comes after the check of required integrity.
// SPEC-PENDING https://github.com/commonfabric/specs/pull/176
pub fn optional_inputs(plan: &ExecutablePlan) -> impl Iterator<Item = InputId> + '_ {
    let optional = |ty: TypeId| matches!(plan.types[ty.0 as usize], TypeDef::Optional { .. });
    let inputs = plan.inputs.iter().filter(move |(id, input)| {
        optional(input.ty)
            && input.wish.is_none()
            && input.default.is_none()
            && !matches!(input.scope, Some(Scope::PerUser | Scope::PerSession))
            && !plan.interface.member_inputs.contains_key(id)
    });
    inputs.map(|(&id, _)| id)
}

/// Gives a value the form in which a type that includes `undefined` holds it.
/// A delivered row can hold the value of such a column without `Some`. A reason
/// stays as it is, because an expression looks for it at the top.
pub fn with_presence(plan: &ExecutablePlan, ty: TypeId, value: Datum) -> Datum {
    if matches!(plan.types[ty.0 as usize], TypeDef::Optional { .. })
        && !matches!(
            *value.value,
            Value::Some(_) | Value::Undefined | Value::Reason(_)
        )
    {
        let label = value.label.clone();
        return Datum::new(Value::Some(value), label);
    }
    value
}

/// Adds the `Some` that `check` expects where the type is `Optional`. A record
/// holds the value of an optional field without it, and an expression passes the
/// value on like that, also as an element of a list. The label of the value is
/// then the label of its presence too. `None` if there is nothing to add.
pub(crate) fn wrapped(
    plan: &ExecutablePlan,
    ty: TypeId,
    datum: &Datum,
    depth: usize,
) -> Option<Datum> {
    if depth >= 32 {
        return None;
    }
    let child = |ty: TypeId, value: &Datum| wrapped(plan, ty, value, depth + 1);
    let fields = |ty: &dyn Fn(u32) -> Option<TypeId>, values: &PlanTable<u32, Datum>| {
        let mut changed = false;
        let values = crate::map_vec(values, |(&id, value)| {
            let new = ty(id).and_then(|ty| child(ty, value));
            changed |= new.is_some();
            (id, new.unwrap_or_else(|| value.clone()))
        });
        changed.then(|| Value::Record(crate::table(values)))
    };
    let value = match (plan.types.get(ty.0 as usize)?, &*datum.value) {
        (TypeDef::Optional { value } | TypeDef::Available { value }, Value::Some(inner)) => {
            Value::Some(child(*value, inner)?)
        }
        // A `once` call can name the type of a result without its `undefined`.
        (_, Value::Some(inner)) => Value::Some(child(ty, inner)?),
        (TypeDef::Optional { .. }, Value::Undefined | Value::Reason(_)) => return None,
        (TypeDef::Optional { value }, _) => {
            Value::Some(child(*value, datum).unwrap_or_else(|| datum.clone()))
        }
        (TypeDef::Array { element }, Value::Array(items)) => {
            let mut changed = false;
            let items = crate::map_vec(items, |item| {
                let new = child(*element, item);
                changed |= new.is_some();
                new.unwrap_or_else(|| item.clone())
            });
            changed.then_some(Value::Array(items))?
        }
        (TypeDef::Union { cases }, Value::Union { tag, payload }) => Value::Union {
            tag: *tag,
            payload: child(*cases.get(tag)?, payload)?,
        },
        (TypeDef::Record { fields: types }, Value::Record(values)) => {
            fields(&|id| types.get(&id).map(|field| field.ty), values)?
        }
        (TypeDef::Row { fields: types }, Value::Record(values)) => {
            fields(&|id| types.get(&FieldId(id)).map(|field| field.ty), values)?
        }
        _ => return None,
    };
    Some(Datum::new(value, datum.label.clone()))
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
            let mut content = content.clone();
            content.label = crate::cfc::observe(labels, &content.label, &value.label)?;
            Ok(content)
        })
        .transpose()
}

/// Gives an optional field of an event the value itself. A row that a query
/// or a call computed can still hold it as `Some`.
pub fn event(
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
        event.replace_data(&Datum::new(Value::Record(values), event.label.clone()));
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
                return v.value == value.value;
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
    use commonfabric_core_kernel::{Atom, IntegrityAtom, Label, TimedLabel};

    // The value is passed on unchanged and keeps its author. Whoever may not know
    // whether the field is present may not read it.
    #[test]
    fn an_optional_field_of_an_event_keeps_the_author_and_the_label_of_its_presence() {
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
        let author = vec![IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: None,
        }];
        let secret = vec![vec![Atom::User("alice".into())]];
        let [authored, presence, both] = [
            (vec![], author.clone()),
            (secret.clone(), vec![]),
            (secret, author),
        ]
        .map(|(confidentiality, integrity)| {
            let label = Label {
                confidentiality,
                integrity,
            };
            labels.intern(label).unwrap()
        });
        let text = |label: &TimedLabel| Datum::new(Value::Text("a".into()), label.clone());
        let sent = |value| Datum::new(Value::Record([(0, value)].into()), public.clone());
        let mut event = sent(Datum::new(Value::Some(text(&authored)), presence));
        super::event(&plan, row, &mut event, &mut labels).unwrap();
        assert_eq!(event, sent(text(&both)));
    }
}
