//! Initial rows for stored collections. An occurrence belongs to one
//! instance and relation even when two records have identical fields.

use commonfabric_core_ir::{
    identity::{Cause, SpaceIdentity, mint},
    plan::{ExecutablePlan, FieldId, InputId, Literal, RelationId},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::{
    binding::{self, Error, Row, Store},
    instances::Instance,
    schema::{Index, RelationKey, Value},
};
use std::collections::BTreeMap;

/// Creation arguments and declared defaults share the same row identity
/// and order. The caller adds any column policies before publication.
pub fn initial_occurrence(
    identity: &SpaceIdentity,
    instance: Instance,
    relation: RelationId,
    ordinal: u64,
    fields: BTreeMap<u32, Value>,
    indexes: &[Index],
    existence: u32,
) -> Row {
    let id = mint(
        identity,
        &Cause::Occurrence {
            collection: instance.id,
            ingress: relation.0.into(),
            ordinal,
        },
    );
    Row {
        id: *id.as_bytes(),
        owner: *instance.id.as_bytes(),
        partition: 0,
        issuer: None,
        expiry: None,
        version: 0,
        occurrence: Some(ordinal.to_be_bytes().to_vec()),
        labels: binding::RowLabels {
            existence,
            ..Default::default()
        },
        fields,
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: indexes.iter().map(|&index| (index, existence)).collect(),
    }
}

/// Materializes verified LANG-14 literals only for a fresh instance.
/// The verifier excludes policy overrides, so the instance floor applies
/// uniformly to membership, field values and every index.
pub fn collection_defaults(
    store: &Store,
    instance: Instance,
    plan: &ExecutablePlan,
    floor: u32,
    supplied: impl Fn(InputId, RelationId) -> bool,
) -> binding::Result<Vec<(RelationKey, Row)>> {
    let mut rows = Vec::new();
    if plan.interface.collection_defaults.is_empty() {
        return Ok(rows);
    }
    let identity = store.space_identity()?;
    let public = LabelDictionary::new().public();
    let invalid = Error::Format("Invalid collection default");
    for (&relation, defaults) in &plan.interface.collection_defaults {
        if supplied(defaults.input, relation) {
            continue;
        }
        let key = RelationKey {
            lineage: instance.lineage,
            relation,
        };
        let indexes = store.indexes(key)?;
        let definition = &plan.relations[&relation];
        for (i, literal) in defaults.rows.iter().enumerate() {
            let Literal::Record { fields } = literal else {
                return Err(invalid);
            };
            let mut values = BTreeMap::new();
            for field in fields {
                let ty = definition.fields[&FieldId(field.field)].ty.ty;
                let datum = crate::eval::constant_datum(&field.value, &public);
                let value = crate::client::encode_field(plan, ty, &datum)
                    .map_err(|_| Error::Format("Invalid collection default field"))?;
                values.insert(field.field, value);
            }
            let mut row = initial_occurrence(
                &identity, instance, relation, i as u64, values, &indexes, floor,
            );
            if floor != 0 {
                row.field_labels
                    .extend(definition.fields.keys().map(|id| (id.0, floor)));
            }
            rows.push((key, row));
        }
    }
    Ok(rows)
}
