//! Adds stored columns without rewriting the rows that predate them.

use super::{Database, Error, Result, Row, Snapshot, from_bytes, rows, to_bytes};
use crate::schema::{
    Column, Field, Index, RelationKey, Schema, Value, index_id, index_name, table,
};
use commonfabric_core_ir::plan::{
    Constant, ExecutablePlan, FieldId, FieldUse, Literal, RelationDef, RelationId, RelationSource,
    RowKind, StorageClass,
};
use rusqlite::params;
use std::collections::BTreeMap;

// An added column gets its first value from the table declaration. SQLite
// leaves old rows in place and supplies that value on every read until a
// write replaces it. The declaration survives later plan default changes.
fn additive(previous: &Schema, schema: &Schema) -> bool {
    previous.fields.iter().all(|(field, def)| {
        let next = schema.fields.get(field);
        next.is_some_and(|next| next.keeps_column(def))
    }) && previous.indexes == schema.indexes
        && schema
            .fields
            .iter()
            .all(|(id, field)| field.path.is_none() || previous.fields.contains_key(id))
}

// LIFE-6. A public literal needs an explicit public class so it cannot
// inherit writer evidence from the old row. Other labels, packed values
// and external blob references require a migration.
fn column_default(
    def: &RelationDef,
    plan: &ExecutablePlan,
    id: u32,
    field: &Field,
) -> Option<Value> {
    let slot = def.fields.get(&FieldId(id))?;
    if def.source != RelationSource::Stored
        || def.kind != RowKind::Record
        || def.policies.declared_floor.is_some()
        || slot.storage != StorageClass::Column
        || slot.floor.is_some()
        || slot.write_requirement(&def.policies).is_some()
    {
        return None;
    }
    let Constant::Value { ty, value } = plan.constants.get(slot.default?.0 as usize)? else {
        return None;
    };
    if *ty != slot.ty.ty {
        return None;
    }
    let value = match value {
        Literal::String { value } => Value::text(value),
        Literal::Bool { value } => Value::Bool(*value),
        Literal::Number { value } => Value::Number(value.bits()),
        Literal::Int { value } => Value::Int(*value),
        Literal::Enum { tag } => Value::Enum(*tag),
        _ => return None,
    };
    let large = || {
        field.kind.external_column()
            && (field.kind.store(&value)).map_or(true, |v| v.len() > rows::BLOB_THRESHOLD)
    };
    (field.accepts(&value) && !large()).then_some(value)
}

/// Finds the first value of each added field, or an added field without one.
fn column_defaults(
    plan: &ExecutablePlan,
    relation: RelationId,
    previous: &Schema,
    schema: &Schema,
) -> std::result::Result<BTreeMap<u32, Value>, u32> {
    let mut defaults = BTreeMap::new();
    for (&id, field) in &schema.fields {
        if !field.requires_top_level_value() || previous.fields.contains_key(&id) {
            continue;
        }
        let def = plan.relations.get(&relation).ok_or(id)?;
        let value = column_default(def, plan, id, field).ok_or(id)?;
        defaults.insert(id, value);
    }
    match defaults.first_key_value() {
        Some((&id, _)) if !additive(previous, schema) => Err(id),
        _ => Ok(defaults),
    }
}

/// Reports whether `add` completes the change without copying the rows.
pub(super) fn adds_in_place(
    plan: &ExecutablePlan,
    relation: RelationId,
    previous: &Schema,
    schema: &Schema,
) -> bool {
    additive(previous, schema) && column_defaults(plan, relation, previous, schema).is_ok()
}

/// Reports whether populated rows lack a value that the schema requires.
pub(super) fn lacks_default(
    plan: &ExecutablePlan,
    relation: RelationId,
    previous: &Schema,
    schema: &Schema,
) -> bool {
    column_defaults(plan, relation, previous, schema).is_err()
}

impl Snapshot<'_> {
    /// Finds a field that keeps a source installation from accepting this plan,
    /// by the same tests as the installing transaction. An empty table needs no
    /// values for added fields.
    pub fn needs_column_migration(&self, plan: &ExecutablePlan) -> Result<Option<FieldUse>> {
        for (relation, schema) in Schema::derive(plan).map_err(Error::Format)? {
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            let Some(previous) = self.catalog.schemas.get(&key) else {
                continue;
            };
            let field = if let Some((id, _)) = super::unmapped_field(previous, &schema, true) {
                id
            } else if let Err(id) = column_defaults(plan, relation, previous, &schema)
                && !self.relation_is_empty(key)?
            {
                id
            } else {
                continue;
            };
            let field = FieldId(field);
            return Ok(Some(FieldUse { relation, field }));
        }
        Ok(None)
    }
}

pub(super) fn add(
    db: &Database,
    key: RelationKey,
    plan: &ExecutablePlan,
    previous: &Schema,
    schema: &Schema,
) -> Result<bool> {
    let table = &schema.table(key);
    let defaults = match column_defaults(plan, key.relation, previous, schema) {
        Ok(defaults) => defaults,
        Err(_)
            if db
                .query(&format!("SELECT 1 FROM {table} LIMIT 1"), [], |_| Ok(()))?
                .is_empty() =>
        {
            BTreeMap::new()
        }
        Err(_) => {
            return Err(Error::Format(
                "Adding a required field to a populated relation requires a lifecycle migration",
            ));
        }
    };
    if additive(previous, schema) {
        let mut charge = 0;
        for (&field, def) in &schema.fields {
            if previous.fields.contains_key(&field) {
                continue;
            }
            if let Some(value) = defaults.get(&field) {
                let mut bytes = def.kind.store(value)?;
                charge += super::sender::field_bytes(&bytes) + 4;
                if def.kind.external_column() {
                    bytes = rows::column_key(&bytes, None);
                }
                // LabelStore::load_cached verifies that zero is the public class.
                use std::fmt::Write;
                let mut sql = format!(
                    "ALTER TABLE {table} ADD COLUMN l_{field} INTEGER DEFAULT 0;
                     ALTER TABLE {table} ADD COLUMN f_{field} BLOB DEFAULT X'"
                );
                for byte in bytes {
                    write!(sql, "{byte:02x}").unwrap();
                }
                sql.push('\'');
                db.batch(&sql)?;
                continue;
            }
            db.batch(&format!("ALTER TABLE {table} ADD COLUMN l_{field} INTEGER"))?;
            if def.column {
                db.batch(&format!("ALTER TABLE {table} ADD COLUMN f_{field} BLOB"))?;
            }
            if def.reference {
                db.batch(&format!("ALTER TABLE {table} ADD COLUMN k_{field} BLOB"))?;
            }
        }
        if !defaults.is_empty() {
            // SHARE-25 counts each added slot and its explicit label.
            db.execute(
                "UPDATE sender_rows SET bytes=bytes+? WHERE lineage=? AND relation=?",
                params![charge, key.lineage.0, key.relation.0],
            )?;
            let through = crate::log::meta(db, "batch")?;
            let mut earlier = introductions(db, key)?;
            earlier.extend(
                defaults
                    .into_iter()
                    .map(|(id, value)| (id, (through, value))),
            );
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES (?,?)",
                params![history_key(key), to_bytes(&earlier)?],
            )?;
        }
        return Ok(true);
    }
    Ok(false)
}

// A source install has no prior-row records. Save the last earlier batch
// with the literal in the same transaction. The lineage and relation ID
// survive table rebuilds, and later revisions can change their defaults.
fn history_key(key: RelationKey) -> String {
    format!("column-defaults/v1/{}", table(key))
}

fn introductions(db: &Database, key: RelationKey) -> Result<BTreeMap<u32, (u64, Value)>> {
    let mut records = db.query("SELECT v FROM meta WHERE k=?", [history_key(key)], |row| {
        row.get::<_, Vec<u8>>(0)
    })?;
    records
        .pop()
        .map_or_else(|| Ok(BTreeMap::new()), |bytes| from_bytes(&bytes))
}

/// The columns of a relation's present table that an earlier row lacks.
pub(crate) struct LaterColumns<'a> {
    schema: &'a Schema,
    added: BTreeMap<u32, Value>,
}

impl Snapshot<'_> {
    pub(crate) fn later_columns(&self, key: RelationKey, batch: u64) -> Result<LaterColumns<'_>> {
        let schema = self.catalog.schema(key)?;
        let mut added = BTreeMap::new();
        for (id, (through, value)) in introductions(self.db, key)? {
            if through >= batch
                && let Some(field) = schema.fields.get(&id)
            {
                if !field.accepts(&value) || field.path.is_some() {
                    return Err(Error::Format("Invalid column introduction"));
                }
                added.insert(id, value);
            }
        }
        Ok(LaterColumns { schema, added })
    }
}

impl LaterColumns<'_> {
    /// Whether the table still has a column. A pattern can retire one.
    pub(crate) fn is_stored(&self, id: u32) -> bool {
        self.schema.fields.contains_key(&id)
    }

    pub(crate) fn contains(&self, id: u32) -> bool {
        self.added.contains_key(&id)
    }

    pub(crate) fn omit(&self, rows: &mut BTreeMap<[u8; 32], Row>) {
        for field in self.added.keys() {
            for row in rows.values_mut() {
                row.fields.remove(field);
                row.field_labels.remove(field);
            }
        }
    }

    pub(crate) fn supply(&self, row: &mut Row) {
        for (&id, value) in &self.added {
            row.fields.insert(id, value.clone());
            row.field_labels.insert(id, 0);
        }
        // The log keeps a label for each column that the row had. A column
        // without a value needs none once the table has lost it. A value
        // stays, so that the history refuses the row.
        let fields = &row.fields;
        let kept = |id: &u32| self.is_stored(*id) || fields.contains_key(id);
        row.field_labels.retain(|id, _| kept(id));
        row.reference_labels.retain(|id, _| kept(id));
    }

    /// The indexes for which a stored row has an entry.
    pub(crate) fn indexes(&self) -> impl Iterator<Item = Index> {
        self.schema.indexes.keys().map(|name| index_id(name))
    }

    /// The columns by which the table orders one of its indexes. The version
    /// that wrote a row can order an index with the same ID by others.
    pub(crate) fn index_keys(&self, index: Index) -> impl Iterator<Item = u32> {
        let access = self.schema.indexes.get(&index_name(index));
        let keys = access.into_iter().flat_map(|access| &access.keys);
        keys.filter_map(|(column, _)| match *column {
            Column::Field(id) => Some(id),
            _ => None,
        })
    }
}
