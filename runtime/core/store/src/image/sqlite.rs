//! Loads an image from the rows visible in one SQLite snapshot.

use std::sync::Arc;

use crate::{
    binding::{self, Snapshot},
    schema::RelationKey,
};

use super::{
    Error, MemoryAccounting, ReferenceLabels, RelationColumnSpec, RelationImage, Row, RowLabels,
};

impl MemoryAccounting {
    /// Scans the relation once in the supplied SQLite snapshot. The caller
    /// passes that snapshot's positions and intervening batches at installation.
    pub fn load_relation_from_snapshot(
        &self,
        snapshot: &Snapshot<'_>,
        relation: RelationKey,
        spec: &RelationColumnSpec,
    ) -> binding::Result<Arc<RelationImage>> {
        let rows = snapshot.scan_relation(relation)?;
        self.build_relation(relation, spec, rows.into_iter().map(Row::from))
            .map_err(|error| match error {
                Error::InvalidValue => crate::schema::key::InvalidKey.into(),
                Error::Format(message) => binding::Error::Format(message),
            })
    }
}

impl From<binding::Row> for Row {
    fn from(row: binding::Row) -> Self {
        Self {
            id: row.id,
            partition: row.partition,
            owner: row.owner,
            issuer: row.issuer,
            labels: RowLabels {
                declared: row.labels.declared,
                derived: row.labels.derived,
                integrity: row.labels.integrity,
                existence: row.labels.existence,
                link: row.labels.link,
            },
            expiry: row.expiry,
            version: row.version,
            occurrence: row.occurrence,
            fields: row.fields,
            field_labels: row.field_labels,
            reference_labels: row
                .reference_labels
                .into_iter()
                .map(|(id, labels)| {
                    (
                        id,
                        ReferenceLabels {
                            link: labels.link,
                            supplier: labels.supplier,
                            requirement: labels.requirement,
                        },
                    )
                })
                .collect(),
            visibility: row.visibility,
        }
    }
}
