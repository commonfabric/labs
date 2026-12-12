//! Resolves instance inputs and stable per-element state for a verified site.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, SpaceIdentity, mint},
    plan::{ElementIdentity, ExportName, FieldId, ParameterId},
};
use commonfabric_core_store::schema::key::Kind;

use crate::Refusal;

#[cfg(not(target_arch = "wasm32"))]
mod durable;
#[cfg(not(target_arch = "wasm32"))]
pub use durable::*;

mod query;
pub use query::*;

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
        if self.parameters != source.parameters || (self.allow_skip && !source.allow_skip) {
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
                        (Some(want), Some(have)) => {
                            have.current == want.current || have.former.contains(&want.current)
                        }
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
