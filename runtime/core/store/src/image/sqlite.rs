//! Loads an image from the rows visible in one SQLite snapshot.

use std::sync::Arc;

use crate::{
    binding::{self, Snapshot},
    schema::RelationKey,
};

use super::{
    DeltaBatch, Error, MemoryAccounting, MemoryImage, Positions, ReferenceLabels,
    RelationColumnSpec, RelationImage, Row, RowLabels,
};

impl Snapshot<'_> {
    /// Reads the full durable position visible to this read transaction.
    pub fn image_positions(&self) -> binding::Result<Positions> {
        let db = self.db();
        let read_counter = |key| {
            let values = db.query("SELECT v FROM meta WHERE k = ?", [key], |row| {
                row.get::<_, [u8; 8]>(0)
            })?;
            Ok::<_, binding::Error>(values.first().copied().map_or(0, u64::from_le_bytes))
        };
        let partitions = db.query("SELECT part, position FROM partitions", [], |row| {
            Ok((row.get::<_, u32>(0)?, row.get::<_, u64>(1)?))
        })?;
        if partitions.iter().any(|&(part, _)| part == 0) {
            return Err(binding::Error::Format(
                "Space partition position belongs in metadata",
            ));
        }
        Ok(Positions {
            generation: read_counter("generation")?,
            batch: read_counter("batch")?,
            space_position: read_counter("space_position")?,
            partitions: partitions.into_iter().collect(),
        })
    }
}

impl MemoryAccounting {
    /// Returns the scanned rows and the durable position of the same SQLite snapshot.
    pub fn load_relation_from_snapshot(
        &self,
        snapshot: &Snapshot<'_>,
        relation: RelationKey,
        spec: &RelationColumnSpec,
    ) -> binding::Result<(Positions, Arc<RelationImage>)> {
        let positions = snapshot.image_positions()?;
        let convert = |error| match error {
            Error::InvalidValue => binding::Error::from(crate::schema::key::InvalidKey),
            Error::Format(message) => binding::Error::Format(message),
        };
        let mut loaded = RelationImage::new::<true>(self, relation, spec).map_err(convert)?;
        let mut ids = Vec::new();
        snapshot.scan_batches(relation, |batch| {
            let rows = batch.into_iter().map(Row::from).collect::<Vec<_>>();
            loaded.append_sorted(&mut ids, &rows).map_err(convert)
        })?;
        loaded.finish_sorted(&ids);
        Ok((positions, Arc::new(loaded)))
    }
}

impl MemoryImage {
    /// Installs a SQLite load after checking its observed position against the durable deltas.
    pub fn install_loaded_relation(
        &mut self,
        (base, loaded): (Positions, Arc<RelationImage>),
        catch_up: &[DeltaBatch],
    ) -> super::Result<()> {
        self.install_relation(loaded, &base, catch_up)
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
            expiry: row.expiry.map(|t| t.0),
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
