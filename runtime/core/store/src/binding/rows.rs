//! Reads class-led windows and stores one copy of each field value.

#![forbid(unsafe_code)]

use std::{borrow::Cow, collections::BTreeMap};

use rusqlite::{Params, params, params_from_iter, types::Value as Sql};
use sha2::{Digest, Sha256};

use crate::{
    LabelClassId,
    schema::{
        Index, RelationKey, Schema, Value, index_id, index_name, key,
        packed::{Layout, Slot},
        physical_index, table,
    },
};

use super::{Catalog, Error, Result, Snapshot, Writer, connection::Database};

const BLOB_THRESHOLD: usize = 512;

/// Labels that apply to a row as a whole.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowLabels {
    pub declared: LabelClassId,
    pub derived: LabelClassId,
    pub integrity: LabelClassId,
    pub existence: LabelClassId,
    pub link: LabelClassId,
}

/// Overrides for a reference's own label and integrity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReferenceLabels {
    pub link: LabelClassId,
    pub supplier: LabelClassId,
    pub requirement: LabelClassId,
}

/// A materialized row keyed by permanent field IDs for the trusted executor.
/// A nested field with its own identifier occupies a separate slot from its root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub id: [u8; 32],
    pub partition: u32,
    pub owner: [u8; 32],
    pub issuer: Option<[u8; 32]>,
    pub labels: RowLabels,
    pub expiry: Option<i64>,
    pub version: i64,
    pub occurrence: Option<Vec<u8>>,
    pub fields: BTreeMap<u32, Value>,
    pub field_labels: BTreeMap<u32, LabelClassId>,
    pub reference_labels: BTreeMap<u32, ReferenceLabels>,
    /// Decisions supplied by the kernel-facing writer, one class per index.
    pub visibility: BTreeMap<Index, LabelClassId>,
}

/// A bounded seek over a single visibility class approved by the kernel.
pub struct Window<'a> {
    pub index: Index,
    pub class: LabelClassId,
    /// Equality predicates over consecutive leading index keys. `None` matches absence.
    pub prefix: &'a [Option<Value>],
    pub reverse: bool,
    pub limit: u32,
}

impl Snapshot<'_> {
    /// Returns up to the requested number of rows in one class and key range.
    pub fn window(&self, relation: RelationKey, window: Window<'_>) -> Result<Vec<Row>> {
        let schema = self.catalog.schema(relation)?;
        let table = table(relation);
        let name = index_name(window.index);
        let Some(access) = schema.indexes.get(&name) else {
            return Err(Error::Format("Index is absent from the installed relation"));
        };
        if window.prefix.len() > access.keys.len() {
            return Err(Error::Format("Seek prefix exceeds its index key"));
        }
        let mut parameters = vec![integer(window.class)];
        let mut filters = vec![format!("v_{name} = ?")];
        for (&(column, _), value) in access.keys.iter().zip(window.prefix) {
            let (name, order, kind) = schema.column(column);
            if matches!(
                column,
                crate::schema::Column::Field(_) | crate::schema::Column::Occurrence
            ) {
                filters.push(format!("({name} IS NULL) = ?"));
                parameters.push(integer(key::presence(value.as_ref())));
            }
            if let Some(value) = value {
                let stored = kind.store(value)?;
                parameters.push(Sql::Blob(kind.order_bytes(&stored).to_vec()));
                filters.push(format!("{order} = ?"));
            } else if name == "owner" || name == "id" {
                return Ok(Vec::new());
            } else {
                filters.push(format!("{order} IS NULL"));
            }
        }
        parameters.push(integer(window.limit));
        let physical = physical_index(&table, &name, window.reverse);
        let sql = format!(
            "SELECT {} FROM {table} INDEXED BY {physical} WHERE {} ORDER BY {} LIMIT ?",
            schema.value_columns().join(", "),
            filters.join(" AND "),
            schema.order(access, window.reverse),
        );
        select_rows(self.db, &sql, params_from_iter(parameters), schema)?
            .into_iter()
            .map(|raw| raw.decode(self.db, self.catalog, &table, schema))
            .collect()
    }
}

impl Writer<'_> {
    /// Inserts or replaces a row in the current transaction.
    pub fn upsert(&self, relation: RelationKey, row: &Row) -> Result<()> {
        let table = table(relation);
        let schema = self.catalog.schema(relation)?;
        upsert(self.db, self.catalog, &table, &table, schema, row)
    }

    /// Deletes a row and releases its large value references.
    pub fn delete(&self, relation: RelationKey, id: &[u8; 32]) -> Result<bool> {
        self.catalog.schema(relation)?;
        let table = table(relation);
        let mut prior = previous_payload(self.db, &table, id)?;
        if let Some(payload) = prior.pop() {
            self.db
                .execute(&format!("DELETE FROM {table} WHERE id = ?"), [id])?;
            release_payload(self.db, self.catalog, &table, &payload)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Finds expiry candidates for the engine in expiry order.
    pub fn expiring(
        &self,
        relation: RelationKey,
        through: i64,
        limit: u32,
    ) -> Result<Vec<[u8; 32]>> {
        self.catalog.schema(relation)?;
        let table = table(relation);
        self.db.query(
            &format!(
                "SELECT id FROM {table} INDEXED BY {table}_exp
                WHERE expiry IS NOT NULL AND expiry <= ? ORDER BY expiry, id LIMIT ?"
            ),
            params![through, limit],
            |row| row.get(0),
        )
    }
}

pub(super) struct RawRow {
    row: Row,
    pub(super) payload: Vec<u8>,
    columns: BTreeMap<u32, Vec<u8>>,
}

impl RawRow {
    pub(super) fn decode(
        &self,
        db: &Database,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
    ) -> Result<Row> {
        db.record_decode();
        let mut row = self.row.clone();
        let layout = catalog.layout(table, Layout::payload_layout(&self.payload)?)?;
        let mut query_error = None;
        let unpacked = layout.decode(&self.payload, |hash| {
            let response = db.query("SELECT bytes FROM blobs WHERE hash = ?", [hash], |row| {
                row.get(0)
            });
            match response {
                Ok(mut rows) => rows
                    .pop()
                    .filter(|bytes: &Vec<u8>| Sha256::digest(bytes).as_slice() == hash),
                Err(error) => {
                    query_error = Some(error);
                    None
                }
            }
        });
        if let Some(error) = query_error {
            return Err(error);
        }
        row.fields = unpacked?;
        for (&field, value) in &self.columns {
            row.fields
                .insert(field, schema.fields[&field].kind.load(value)?);
        }
        Ok(row)
    }
}

pub(super) fn select_rows(
    db: &Database,
    sql: &str,
    parameters: impl Params,
    schema: &Schema,
) -> Result<Vec<RawRow>> {
    db.query(sql, parameters, |raw| {
        let mut row = Row {
            id: raw.get(0)?,
            partition: raw.get(1)?,
            owner: raw.get(2)?,
            issuer: raw.get(3)?,
            labels: RowLabels {
                declared: raw.get(4)?,
                derived: raw.get(5)?,
                integrity: raw.get(6)?,
                existence: raw.get(7)?,
                link: raw.get(8)?,
            },
            expiry: raw.get(9)?,
            version: raw.get(10)?,
            occurrence: raw.get(11)?,
            fields: BTreeMap::new(),
            field_labels: BTreeMap::new(),
            reference_labels: BTreeMap::new(),
            visibility: BTreeMap::new(),
        };
        let mut columns = BTreeMap::new();
        let mut slot = crate::schema::HEADER.len();
        for (&id, def) in &schema.fields {
            if def.column {
                if let Some(value) = raw.get(slot)? {
                    columns.insert(id, value);
                }
                slot += 1;
            }
            if let Some(label) = raw.get(slot)? {
                row.field_labels.insert(id, label);
            }
            slot += 1;
            if def.reference {
                if let Some(bytes) = raw.get::<_, Option<[u8; 12]>>(slot)? {
                    row.reference_labels.insert(
                        id,
                        ReferenceLabels {
                            link: u32::from_be_bytes(bytes[0..4].try_into().expect("four bytes")),
                            supplier: u32::from_be_bytes(
                                bytes[4..8].try_into().expect("four bytes"),
                            ),
                            requirement: u32::from_be_bytes(
                                bytes[8..12].try_into().expect("four bytes"),
                            ),
                        },
                    );
                }
                slot += 1;
            }
        }
        for name in schema.indexes.keys() {
            row.visibility.insert(index_id(name), raw.get(slot)?);
            slot += 1;
        }
        Ok(RawRow {
            row,
            payload: raw.get(12)?,
            columns,
        })
    })
}

pub(super) fn upsert(
    db: &Database,
    catalog: &Catalog,
    relation: &str,
    table: &str,
    schema: &Schema,
    row: &Row,
) -> Result<()> {
    if row
        .fields
        .keys()
        .chain(row.field_labels.keys())
        .any(|id| !schema.fields.contains_key(id))
        || row.reference_labels.keys().any(|id| {
            !schema.fields.get(id).is_some_and(|field| field.reference)
                || !row.fields.contains_key(id)
        })
    {
        return Err(Error::Format(
            "Row contains a value or label outside its relation schema",
        ));
    }
    if row.visibility.len() != schema.indexes.len() {
        return Err(Error::Format(
            "A row must carry exactly one visibility class per index",
        ));
    }
    let mut fields = Cow::Borrowed(&row.fields);
    if schema.fields.values().any(|field| field.path.is_some()) {
        schema
            .separate_nested(fields.to_mut())
            .map_err(Error::Format)?;
    }
    let packed = fields
        .iter()
        .filter(|(id, _)| !schema.fields[id].column)
        .map(|(&id, value)| (id, value.clone()))
        .collect();
    let layout = catalog.layout(relation, schema.layout)?;
    let mut blobs = BTreeMap::<[u8; 32], (Vec<u8>, usize)>::new();
    let payload = layout.encode(&packed, |bytes| {
        if bytes.len() <= BLOB_THRESHOLD {
            return None;
        }
        let hash = Sha256::digest(bytes).into();
        blobs.entry(hash).or_insert_with(|| (bytes.to_vec(), 0)).1 += 1;
        Some(hash)
    })?;
    let mut values = vec![
        blob(&row.id),
        integer(row.partition),
        blob(&row.owner),
        row.issuer.as_ref().map_or(Sql::Null, |id| blob(id)),
        integer(row.labels.declared),
        integer(row.labels.derived),
        integer(row.labels.integrity),
        integer(row.labels.existence),
        integer(row.labels.link),
        row.expiry.map_or(Sql::Null, integer),
        integer(row.version),
        row.occurrence.as_ref().map_or(Sql::Null, |key| blob(key)),
        Sql::Blob(payload),
    ];
    for (&id, field) in &schema.fields {
        if field.column {
            let value = fields
                .get(&id)
                .map(|value| field.kind.store(value))
                .transpose()?;
            values.push(value.map_or(Sql::Null, Sql::Blob));
        }
        values.push(
            row.field_labels
                .get(&id)
                .copied()
                .map_or(Sql::Null, integer),
        );
        if field.reference {
            let labels = row.reference_labels.get(&id).map_or(Sql::Null, |label| {
                Sql::Blob(
                    [label.link, label.supplier, label.requirement]
                        .into_iter()
                        .flat_map(u32::to_be_bytes)
                        .collect(),
                )
            });
            values.push(labels);
        }
    }
    for name in schema.indexes.keys() {
        let label = row
            .visibility
            .get(&index_id(name))
            .ok_or(Error::Format("A row is missing an index visibility class"))?;
        values.push(integer(*label));
    }
    let change_blobs = !blobs.is_empty()
        || catalog
            .layouts
            .values()
            .any(|(owner, layout)| owner == relation && !layout.fields().is_empty());
    if change_blobs {
        let mut old = BTreeMap::new();
        if let Some(payload) = previous_payload(db, table, &row.id)?.pop() {
            old = payload_hashes(catalog, relation, &payload)?;
        }
        for (hash, (bytes, refs)) in blobs {
            let previous = old.remove(&hash).unwrap_or(0);
            if refs > previous {
                db.execute(
                    "INSERT INTO blobs VALUES (?, ?, ?)
                     ON CONFLICT(hash) DO UPDATE SET refs = refs + excluded.refs",
                    params![hash, refs - previous, bytes],
                )?;
            } else if refs < previous {
                release(db, &hash, previous - refs)?;
            }
        }
        for (hash, refs) in old {
            release(db, &hash, refs)?;
        }
    }

    let columns = schema.value_columns();
    let placeholders = vec!["?"; columns.len()].join(", ");
    let updates = columns[1..]
        .iter()
        .map(|name| format!("{name} = excluded.{name}"))
        .collect::<Vec<_>>()
        .join(", ");
    db.execute(
        &format!(
            "INSERT INTO {table} ({}) VALUES ({placeholders})
            ON CONFLICT (id) DO UPDATE SET {updates}",
            columns.join(", ")
        ),
        params_from_iter(values),
    )?;
    Ok(())
}

pub(super) fn release_payload(
    db: &Database,
    catalog: &Catalog,
    table: &str,
    payload: &[u8],
) -> Result<()> {
    for (hash, refs) in payload_hashes(catalog, table, payload)? {
        release(db, &hash, refs)?;
    }
    Ok(())
}

fn payload_hashes(
    catalog: &Catalog,
    relation: &str,
    payload: &[u8],
) -> Result<BTreeMap<[u8; 32], usize>> {
    let layout = catalog.layout(relation, Layout::payload_layout(payload)?)?;
    let mut hashes = BTreeMap::new();
    layout.slots(payload, |_, _, _, slot| {
        if let Slot::External(hash) = slot {
            *hashes.entry(*hash).or_default() += 1;
        }
    })?;
    Ok(hashes)
}

fn release(db: &Database, hash: &[u8; 32], count: usize) -> Result<()> {
    if db.execute(
        "DELETE FROM blobs WHERE hash = ? AND refs = ?",
        params![hash, count],
    )? == 0
        && db.execute(
            "UPDATE blobs SET refs = refs - ? WHERE hash = ?",
            params![count, hash],
        )? == 0
    {
        return Err(Error::Format(
            "A packed row references an unknown large value",
        ));
    }
    Ok(())
}

fn previous_payload(db: &Database, table: &str, id: &[u8; 32]) -> Result<Vec<Vec<u8>>> {
    db.query(
        &format!("SELECT rest FROM {table} WHERE id = ?"),
        [id],
        |row| row.get(0),
    )
}

fn integer(value: impl Into<i64>) -> Sql {
    Sql::Integer(value.into())
}

fn blob(value: &[u8]) -> Sql {
    Sql::Blob(value.to_vec())
}
