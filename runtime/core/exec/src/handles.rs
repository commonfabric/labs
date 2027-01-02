//! Finds the instances that a value names.

use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, FieldId, InterfaceId, RefKind, TypeDef, TypeId},
};

use crate::{Datum, Reference, Refusal, Value};

/// Visits instance handles with the interface from their declared slot.
pub fn visit_handles(
    plan: &ExecutablePlan,
    ty: TypeId,
    datum: &Datum,
    visit: &mut impl FnMut(Id, InterfaceId),
) -> Result<(), Refusal> {
    let schema = plan.types.get(ty.0 as usize).ok_or(Refusal::InvalidInput)?;
    let mut child = |ty, item: &Datum| visit_handles(plan, ty, item, visit);
    match (schema, &*datum.value) {
        (
            TypeDef::Reference {
                kind: RefKind::Instance { interface },
            },
            Value::Reference(Reference::Handle(id)),
        ) => visit(*id, *interface),
        (TypeDef::Row { fields }, Value::Record(items)) => {
            for (&id, item) in items {
                child(
                    fields.get(&FieldId(id)).ok_or(Refusal::InvalidInput)?.ty,
                    item,
                )?;
            }
        }
        (TypeDef::Record { fields }, Value::Record(items)) => {
            for (id, item) in items {
                child(fields.get(id).ok_or(Refusal::InvalidInput)?.ty, item)?;
            }
        }
        (TypeDef::Array { element }, Value::Array(items))
        | (TypeDef::Set { element }, Value::Set(items)) => {
            for item in items {
                child(*element, item)?;
            }
        }
        (TypeDef::Map { key, value }, Value::Map(items)) => {
            for (k, v) in items {
                child(*key, k)?;
                child(*value, v)?;
            }
        }
        (TypeDef::Optional { value } | TypeDef::Available { value }, Value::Some(item)) => {
            child(*value, item)?
        }
        (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
            child(*cases.get(tag).ok_or(Refusal::InvalidInput)?, payload)?
        }
        _ => {}
    }
    Ok(())
}
