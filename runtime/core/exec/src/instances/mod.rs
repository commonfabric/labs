//! Resolves instance inputs and stable per-element state for a verified site.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, SpaceIdentity, mint},
    plan::{
        ElementIdentity, ExecutablePlan, ExportName, FieldId, InterfaceId, ParameterId, RefKind,
        TypeDef, TypeId,
    },
};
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
    plan.holds_instance(ty, None)
}

/// Replaces each instance handle in `datum` by what `name` returns for it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn rename_handles(datum: &mut Datum, name: &impl Fn(Id) -> Id) {
    rename_references(datum, &|reference| {
        if let Reference::Handle(id) = reference {
            *id = name(*id);
        }
    });
}

/// Visits references in values, including the bindings of a configured pattern.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn rename_references(datum: &mut Datum, name: &impl Fn(&mut Reference)) {
    let rename = |item: &mut Datum| rename_references(item, name);
    match std::rc::Rc::make_mut(&mut datum.value) {
        Value::Reference(Reference::Pattern { bindings, .. }) => {
            bindings.values_mut().for_each(rename)
        }
        Value::Reference(reference) => name(reference),
        Value::Record(fields) => fields.values_mut().for_each(rename),
        Value::Object(fields) => fields.iter_mut().map(|(_, item)| item).for_each(rename),
        Value::Array(items) | Value::Set(items) => items.iter_mut().for_each(rename),
        Value::Map(items) => items.iter_mut().flat_map(|(k, v)| [k, v]).for_each(rename),
        Value::Some(item) | Value::Union { payload: item, .. } => rename(item),
        _ => {}
    }
}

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
