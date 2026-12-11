//! Reads class-led windows and stores one copy of each field value.

#![forbid(unsafe_code)]

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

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
        let Some((sql, parameters)) = window_query(relation, schema, &window)? else {
            return Ok(Vec::new());
        };
        let table = table(relation);
        select_rows(self.db, &sql, params_from_iter(parameters), schema)?
            .into_iter()
            .map(|raw| raw.decode(self.db, self.catalog, &table, schema))
            .collect()
    }
}

fn window_query(
    relation: RelationKey,
    schema: &Schema,
    window: &Window<'_>,
) -> Result<Option<(String, Vec<Sql>)>> {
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
        use crate::schema::Column;
        let (name, order, kind) = schema.column(column);
        if matches!(column, Column::Field(_) | Column::Occurrence) {
            filters.push(format!("({name} IS NULL) = ?"));
            parameters.push(integer(key::presence(value.as_ref())));
        }
        if let Some(value) = value {
            if let Column::Field(id) = column
                && !schema.fields[&id].accepts(value)
            {
                return Err(key::InvalidKey.into());
            }
            let stored = kind.store(value)?;
            if matches!(column, Column::Field(_)) && kind.external_column() {
                parameters.push(Sql::Blob(inline_column(&stored)));
                filters.push(format!("{order} = CAST(? AS TEXT)"));
            } else {
                parameters.push(Sql::Blob(kind.order_bytes(&stored).to_vec()));
                filters.push(format!("{order} = ?"));
            }
        } else if matches!(column, Column::Owner | Column::Id) {
            return Ok(None);
        } else {
            filters.push(format!("{order} IS NULL"));
        }
    }
    parameters.push(integer(window.limit));
    let physical = physical_index(&table, &name, window.reverse);
    let order = schema.order(access, window.reverse, window.prefix.len());
    let order = if order.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {order}")
    };
    let sql = format!(
        "SELECT {} FROM {table} INDEXED BY {physical} WHERE {}{order} LIMIT ?",
        schema.value_columns().join(", "),
        filters.join(" AND "),
    );
    Ok(Some((sql, parameters)))
}

impl Writer<'_> {
    /// Inserts or replaces a row in the current transaction.
    pub fn upsert(&self, relation: RelationKey, row: &Row) -> Result<()> {
        self.row_operation(|| {
            let table = table(relation);
            let schema = self.catalog.schema(relation)?;
            upsert(self.db, self.catalog, &table, &table, schema, row)
        })
    }

    /// Deletes a row and releases its large value references.
    pub fn delete(&self, relation: RelationKey, id: &[u8; 32]) -> Result<bool> {
        self.row_operation(|| {
            let schema = self.catalog.schema(relation)?;
            let table = table(relation);
            let Some(prior) = previous_row(self.db, &table, id, schema)? else {
                return Ok(false);
            };
            self.db
                .execute(&format!("DELETE FROM {table} WHERE id = ?"), [id])?;
            prior.release_blobs(self.db, self.catalog, &table, schema)?;
            Ok(true)
        })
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
    payload: Vec<u8>,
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
        let unpacked = layout.decode(&self.payload, |hash| match fetch_blob(db, hash) {
            Ok(bytes) => bytes,
            Err(error) => {
                query_error = Some(error);
                None
            }
        });
        if let Some(error) = query_error {
            return Err(error);
        }
        row.fields = unpacked?;
        for (&field, value) in &self.columns {
            let kind = schema.fields[&field].kind;
            let stored = if kind.external_column() {
                match column_slot(value, schema.indexed_field(field))? {
                    Slot::Inline(bytes) => Cow::Borrowed(bytes),
                    Slot::External(hash) => {
                        let bytes = fetch_blob(db, hash)?.ok_or(Error::Format(
                            "A column references an invalid or unknown large value",
                        ))?;
                        let prefix = &value[1..value.len() - hash.len()];
                        if bytes.len() <= BLOB_THRESHOLD || !bytes.starts_with(prefix) {
                            return Err(Error::Format(
                                "External column bytes differ from their key",
                            ));
                        }
                        Cow::Owned(bytes)
                    }
                }
            } else {
                Cow::Borrowed(value.as_slice())
            };
            row.fields.insert(field, kind.load(&stored)?);
        }
        Ok(row)
    }

    pub(super) fn release_blobs(
        &self,
        db: &Database,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
    ) -> Result<()> {
        for hash in self.blob_hashes(catalog, table, schema)? {
            release(db, &hash)?;
        }
        Ok(())
    }

    fn blob_hashes(
        &self,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
    ) -> Result<BTreeSet<[u8; 32]>> {
        let mut hashes = BTreeSet::new();
        let layout = catalog.layout(table, Layout::payload_layout(&self.payload)?)?;
        layout.slots(&self.payload, |_, _, _, slot| {
            if let Slot::External(hash) = slot {
                hashes.insert(*hash);
            }
        })?;
        for (&field, bytes) in &self.columns {
            if schema.fields[&field].kind.external_column()
                && let Slot::External(hash) = column_slot(bytes, schema.indexed_field(field))?
            {
                hashes.insert(*hash);
            }
        }
        Ok(hashes)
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
    schema
        .normalize_values(&mut fields)
        .map_err(Error::Format)?;
    let packed = fields
        .iter()
        .filter(|(id, _)| !schema.fields[id].column)
        .map(|(&id, value)| (id, value.clone()))
        .collect();
    let layout = catalog.layout(relation, schema.layout)?;
    let mut blobs = BTreeMap::<[u8; 32], Vec<u8>>::new();
    let mut externalize = |bytes: &[u8]| {
        if bytes.len() <= BLOB_THRESHOLD {
            return None;
        }
        let hash = Sha256::digest(bytes).into();
        blobs.entry(hash).or_insert_with(|| bytes.to_vec());
        Some(hash)
    };
    let payload = layout.encode(&packed, &mut externalize)?;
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
            values.push(value.map_or(Sql::Null, |bytes| {
                if !field.kind.external_column() {
                    return Sql::Blob(bytes);
                }
                let Some(hash) = externalize(&bytes) else {
                    return Sql::Blob(inline_column(&bytes));
                };
                // Ordered columns retain a bounded prefix. The index collation
                // resolves ties against the same snapshot's immutable blob bytes.
                let mut key = vec![1];
                if schema.indexed_field(id) {
                    key.extend(&bytes[..BLOB_THRESHOLD]);
                }
                key.extend(hash);
                Sql::Blob(key)
            }));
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
        || schema
            .fields
            .values()
            .any(|field| field.column && field.kind.external_column())
        || catalog
            .layouts
            .values()
            .any(|(owner, layout)| owner == relation && !layout.fields().is_empty());
    let mut old = BTreeSet::new();
    if change_blobs && let Some(prior) = previous_row(db, table, &row.id, schema)? {
        old = prior.blob_hashes(catalog, relation, schema)?;
    }
    for (hash, bytes) in blobs {
        if !old.remove(&hash) {
            db.execute(
                "INSERT INTO blobs VALUES (?, 1, ?)
                 ON CONFLICT(hash) DO UPDATE SET refs = refs + 1",
                params![hash, bytes],
            )?;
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
    // The index must still be able to compare the old key during replacement.
    for hash in old {
        release(db, &hash)?;
    }
    Ok(())
}

fn inline_column(bytes: &[u8]) -> Vec<u8> {
    let mut inline = Vec::with_capacity(1 + bytes.len());
    inline.push(0);
    inline.extend(bytes);
    inline
}

fn column_slot(value: &[u8], indexed: bool) -> Result<Slot<'_>> {
    match value.split_first() {
        Some((&0, bytes)) if bytes.len() <= BLOB_THRESHOLD => Ok(Slot::Inline(bytes)),
        Some((&1, bytes)) => {
            let offset = if indexed { BLOB_THRESHOLD } else { 0 };
            if let Some(hash) = bytes.get(offset..).and_then(|bytes| bytes.try_into().ok()) {
                return Ok(Slot::External(hash));
            }
            Err(Error::Format("Invalid external column reference"))
        }
        _ => Err(Error::Format("Invalid column value tag or length")),
    }
}

fn fetch_blob(db: &Database, hash: &[u8; 32]) -> Result<Option<Vec<u8>>> {
    Ok(db
        .query("SELECT bytes FROM blobs WHERE hash = ?", [hash], |row| {
            row.get(0)
        })?
        .pop()
        .filter(|bytes: &Vec<u8>| Sha256::digest(bytes).as_slice() == hash))
}

fn release(db: &Database, hash: &[u8; 32]) -> Result<()> {
    if db.execute("DELETE FROM blobs WHERE hash = ? AND refs = 1", [hash])? == 0
        && db.execute("UPDATE blobs SET refs = refs - 1 WHERE hash = ?", [hash])? == 0
    {
        return Err(Error::Format("A row references an unknown large value"));
    }
    Ok(())
}

fn previous_row(
    db: &Database,
    table: &str,
    id: &[u8; 32],
    schema: &Schema,
) -> Result<Option<RawRow>> {
    select_rows(
        db,
        &format!(
            "SELECT {} FROM {table} WHERE id = ?",
            schema.value_columns().join(", ")
        ),
        [id],
        schema,
    )
    .map(|mut rows| rows.pop())
}

fn integer(value: impl Into<i64>) -> Sql {
    Sql::Integer(value.into())
}

fn blob(value: &[u8]) -> Sql {
    Sql::Blob(value.to_vec())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use rusqlite::OpenFlags;

    use super::*;
    use crate::schema::{Access, Column};

    #[test]
    fn t_store_9_explain_uses_an_index_seek_with_no_temporary_sort() {
        let relation = RelationKey {
            lineage: LineageId([42; 32]),
            relation: RelationId(29),
        };
        let index = Index::Declared(17);
        let schema = Schema {
            layout: 0,
            fields: BTreeMap::new(),
            indexes: BTreeMap::from([(
                index_name(index),
                Access {
                    keys: vec![(Column::Occurrence, false), (Column::Id, false)],
                },
            )]),
        };
        let db = Database::open(
            Path::new(":memory:"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        let table = table(relation);
        db.batch(&schema.create_table(&table)).unwrap();
        for ddl in schema.create_indexes(&table) {
            db.batch(&ddl).unwrap();
        }
        for prefix in [None, Some(Value::Bytes(vec![1, 2, 3]))] {
            for reverse in [false, true] {
                let (sql, params) = window_query(
                    relation,
                    &schema,
                    &Window {
                        index,
                        class: 3,
                        prefix: std::slice::from_ref(&prefix),
                        reverse,
                        limit: 50,
                    },
                )
                .unwrap()
                .unwrap();
                let details = db
                    .query(
                        &format!("EXPLAIN QUERY PLAN {sql}"),
                        params_from_iter(params),
                        |row| row.get::<_, String>(3),
                    )
                    .unwrap();
                let physical = physical_index(&table, &index_name(index), reverse);
                assert!(
                    details.iter().any(|line| line
                        .contains(&format!("SEARCH {table} USING INDEX {physical}"))
                        && line.contains("v_x17=? AND <expr>=? AND occurrence=?")),
                    "{details:?}"
                );
                assert!(
                    !details.iter().any(|line| line.contains("TEMP B-TREE")),
                    "{details:?}"
                );
            }
        }
    }
}
