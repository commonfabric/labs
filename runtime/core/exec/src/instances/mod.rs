//! Resolves instance inputs and stable per-element state for a verified site.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, SpaceIdentity, mint},
    plan::{
        ElementIdentity, ExecutablePlan, ExportName, FieldId, InterfaceId, ParameterId, RefKind,
        TypeDef, TypeId,
    },
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::key::Kind;

use crate::{Datum, Reference, Refusal, Value};

#[cfg(not(target_arch = "wasm32"))]
mod durable;
#[cfg(not(target_arch = "wasm32"))]
pub use durable::*;

mod query;
pub use query::*;

/// Reports whether a schema type can carry an instance handle.
pub fn contains_instance_handle(plan: &ExecutablePlan, ty: TypeId) -> bool {
    fn walk(plan: &ExecutablePlan, ty: TypeId, seen: &mut BTreeSet<TypeId>) -> bool {
        if !seen.insert(ty) {
            return false;
        }
        match plan.types.get(ty.0 as usize) {
            Some(TypeDef::Reference {
                kind: RefKind::Instance { .. },
            }) => true,
            Some(TypeDef::Row { fields }) => fields.values().any(|f| walk(plan, f.ty, seen)),
            Some(TypeDef::Record { fields }) => fields.values().any(|f| walk(plan, f.ty, seen)),
            Some(TypeDef::Array { element } | TypeDef::Set { element }) => {
                walk(plan, *element, seen)
            }
            Some(TypeDef::Map { key, value }) => walk(plan, *key, seen) || walk(plan, *value, seen),
            Some(TypeDef::Optional { value } | TypeDef::Available { value }) => {
                walk(plan, *value, seen)
            }
            Some(TypeDef::Union { cases }) => cases.values().any(|&t| walk(plan, t, seen)),
            _ => false,
        }
    }
    walk(plan, ty, &mut BTreeSet::new())
}

/// Visits instance handles with the interface from their declared slot and
/// the confidentiality of every enclosing selection.
pub fn visit_handles(
    plan: &ExecutablePlan,
    ty: TypeId,
    datum: &Datum,
    parent: &TimedLabel,
    labels: &mut LabelDictionary,
    visit: &mut impl FnMut(Id, InterfaceId, TimedLabel),
) -> Result<(), Refusal> {
    let schema = plan.types.get(ty.0 as usize).ok_or(Refusal::InvalidInput)?;
    let mut child = |ty, item: &Datum| {
        let mark = labels
            .join_ids(parent, &datum.label)
            .map_err(|_| Refusal::Refused)?;
        visit_handles(plan, ty, item, &mark, labels, visit)
    };
    match (schema, &*datum.value) {
        (
            TypeDef::Reference {
                kind: RefKind::Instance { interface },
            },
            Value::Reference(Reference::Handle(id)),
        ) => {
            let mark = labels
                .join_ids(parent, &datum.label)
                .map_err(|_| Refusal::Refused)?;
            visit(*id, *interface, mark);
        }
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

/// A column's physical type and presence contract at an export boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub kind: Kind,
    pub optional: bool,
    pub name: Option<ExportName>,
}

impl Field {
    /// Declares a required field in the same identifier namespace.
    pub fn required(kind: Kind) -> Self {
        Self {
            kind,
            optional: false,
            name: None,
        }
    }
}

/// Reader identifiers paired with the provider's permanent identifiers.
pub type FieldMap = BTreeMap<FieldId, FieldId>;

/// The minimum exported by a member or required of an input.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Shape {
    pub fields: BTreeMap<FieldId, Field>,
    pub allow_skip: bool,
    pub parameters: BTreeMap<ParameterId, Kind>,
}

impl Shape {
    /// Resolves names across locks once. Within a lock IDs match directly.
    pub fn bind(&self, source: &Self) -> Result<FieldMap, Refusal> {
        if self.parameters != source.parameters || (source.allow_skip && !self.allow_skip) {
            return Err(Refusal::InvalidInput);
        }
        let mut used = BTreeSet::new();
        let mut map = FieldMap::new();
        for (&local, expected) in &self.fields {
            let mut matches =
                source
                    .fields
                    .iter()
                    .filter(|(id, field)| match (&expected.name, &field.name) {
                        (Some(want), Some(have)) => have.accepts(want),
                        (None, None) => local == **id,
                        _ => false,
                    });
            let (&remote, actual) = matches.next().ok_or(Refusal::InvalidInput)?;
            if matches.next().is_some()
                || expected.kind != actual.kind
                || expected.optional != actual.optional
                || !used.insert(remote)
            {
                return Err(Refusal::InvalidInput);
            }
            map.insert(local, remote);
        }
        Ok(map)
    }
}

/// Checks the trace at the application site before addressing any state.
pub fn owner(
    space: &SpaceIdentity,
    trace: &ElementIdentity,
    from: Derivation<'_>,
) -> Result<Id, Refusal> {
    let site = match (trace, &from) {
        (ElementIdentity::Input { .. }, Derivation::Input(id)) => return Ok(*id),
        (ElementIdentity::Join { site, .. }, Derivation::Join { .. })
        | (ElementIdentity::Group { site, .. }, Derivation::Group(_))
        | (ElementIdentity::Distinct { site, .. }, Derivation::Distinct(_))
        | (ElementIdentity::SubKey { site, .. }, Derivation::SubKey { .. }) => *site,
        _ => return Err(Refusal::InvalidInput),
    };
    Ok(mint(space, &Cause::Derived { site, from }))
}
