//! Adds stored columns without rewriting the rows that predate them.

use super::{Database, Error, Result, Row, Snapshot, from_bytes, rows, to_bytes};
use crate::schema::{
    Column, Field, Index, RelationKey, Schema, Value, index_id, index_name, table,
};
use commonfabric_core_ir::plan::{ExecutablePlan, IntegrityExpr, PolicyDef, RelationId};
use rusqlite::params;
use std::collections::BTreeMap;

// An added column gets its first value from the table declaration. SQLite
// leaves old rows in place and supplies that value on every read until a
// write replaces it. The declaration survives later plan default changes.
fn additive(previous: &Schema, schema: &Schema) -> bool {
    let retained = |(id, field): (&u32, &Field)| {
        // A field that becomes optional keeps its column.
        let next = schema.fields.get(id);
        next.is_some_and(|next| {
            next.keeps_values(field)
                && (next.kind, next.column, next.reference)
                    == (field.kind, field.column, field.reference)
                && next.path == field.path
        })
    };
    previous.fields.iter().all(retained)
        && previous.indexes == schema.indexes
        && schema
            .fields
            .iter()
            .all(|(id, field)| field.path.is_none() || previous.fields.contains_key(id))
}

fn needs_evidence(policy: &PolicyDef) -> bool {
    policy.integrity != IntegrityExpr::None
        || policy.authorship.is_some()
        || policy.represented_principal.is_some()
        || policy.authorized_writers.is_some()
}

// LIFE-6. A literal needs an explicit public class so it cannot inherit writer
// evidence from the old row. Each read adds the rule of its field. A rule that
// asks for evidence, a packed value and an external blob require a migration.
fn column_defaults(
    plan: &ExecutablePlan,
    relation: RelationId,
    previous: &Schema,
    schema: &Schema,
) -> Option<BTreeMap<u32, Value>> {
    use commonfabric_core_ir::plan::{
        Constant, FieldId, Literal, RelationSource, RowKind, StorageClass,
    };

    let def = plan.relations.get(&relation)?;
    let mut defaults = BTreeMap::new();
    for (&id, field) in &schema.fields {
        if !field.requires_top_level_value() || previous.fields.contains_key(&id) {
            continue;
        }
        let slot = def.fields.get(&FieldId(id))?;
        if def.source != RelationSource::Stored
            || def.kind != RowKind::Record
            || slot.storage != StorageClass::Column
            || [
                def.policies.declared_floor,
                slot.floor,
                slot.write_requirement(&def.policies),
            ]
            .into_iter()
            .flatten()
            .any(|id| plan.policies.get(&id).is_none_or(needs_evidence))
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
        if !field.accepts(&value) {
            return None;
        }
        if field.kind.external_column()
            && field.kind.store(&value).ok()?.len() > rows::BLOB_THRESHOLD
        {
            return None;
        }
        defaults.insert(id, value);
    }
    (defaults.is_empty() || additive(previous, schema)).then_some(defaults)
}

/// Reports whether `add` completes the change without copying the rows.
pub(super) fn adds_in_place(
    plan: &ExecutablePlan,
    relation: RelationId,
    previous: &Schema,
    schema: &Schema,
) -> bool {
    additive(previous, schema) && column_defaults(plan, relation, previous, schema).is_some()
}

/// Reports whether populated rows lack a value that the schema requires.
pub(super) fn lacks_default(
    plan: &ExecutablePlan,
    relation: RelationId,
    previous: &Schema,
    schema: &Schema,
) -> bool {
    column_defaults(plan, relation, previous, schema).is_none()
}

impl Snapshot<'_> {
    /// Tests the same required additions as the installing transaction.
    /// An empty table needs no values for earlier rows.
    pub fn needs_column_migration(&self, plan: &ExecutablePlan) -> Result<bool> {
        for (relation, schema) in Schema::derive(plan).map_err(Error::Format)? {
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            if let Some(previous) = self.catalog.schemas.get(&key)
                && column_defaults(plan, relation, previous, &schema).is_none()
                && !self.relation_is_empty(key)?
            {
                return Ok(true);
            }
        }
        Ok(false)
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
        Some(defaults) => defaults,
        None if db
            .query(&format!("SELECT 1 FROM {table} LIMIT 1"), [], |_| Ok(()))?
            .is_empty() =>
        {
            BTreeMap::new()
        }
        None => {
            return Err(Error::Format(
                "Adding a required field to a populated relation requires a lifecycle migration",
            ));
        }
    };
    if additive(previous, schema) {
        if schema.fields.keys().eq(previous.fields.keys()) {
            // Readers load the catalog again when SQLite's schema version has
            // changed. A field that becomes optional changes no table.
            db.batch("CREATE TABLE catalog_change (id); DROP TABLE catalog_change")?;
        }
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
                // A later version can give the field another type. The default
                // says nothing about that one.
                if !field.accepts(&value) {
                    continue;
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
