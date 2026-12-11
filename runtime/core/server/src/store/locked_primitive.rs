//! Physical column bindings for relations with verified primitive fields.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{
    Connection, OptionalExtension, Row, Transaction, params,
    types::{ToSql, ToSqlOutput, ValueRef},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Program, hash, row_storage::Stored};
use crate::{Failure, Result};

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Integer,
    Boolean,
    String,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    pub(super) id: String,
    pub(super) storage: String,
    pub(super) kind: Kind,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    pub(super) relation_id: String,
    pub(super) fields: Vec<Field>,
}

pub(super) struct Bind<'a>(ValueRef<'a>);

impl ToSql for Bind<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(self.0))
    }
}

pub(super) enum Primitive<'a> {
    Integer(i64),
    Boolean(bool),
    String(&'a [u8]),
}

impl Primitive<'_> {
    pub(super) fn byte_len(&self) -> usize {
        match self {
            Self::Integer(_) => 8,
            Self::Boolean(_) => 1,
            Self::String(bytes) => bytes.len(),
        }
    }

    pub(super) fn decode(self) -> Result<Value> {
        Ok(match self {
            Self::Integer(number) => Value::from(number),
            Self::Boolean(boolean) => Value::from(boolean),
            Self::String(bytes) => {
                Value::from(std::str::from_utf8(bytes).map_err(Failure::internal)?)
            }
        })
    }
}

pub(super) fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn invalid() -> Failure {
    Failure::new(409, "Invalid checked primitive layout")
}

impl Field {
    fn column(&self) -> String {
        format!("f_{}", self.id)
    }

    fn sql_type(&self) -> &'static str {
        self.kind.sql_type()
    }

    fn bind<'a>(&self, row: &'a Map<String, Value>) -> Result<Bind<'a>> {
        row.get(&self.storage)
            .and_then(|value| self.kind.bind(value))
            .ok_or_else(invalid)
    }

    fn read<'a>(&self, row: &'a Row<'_>, i: usize) -> Result<Primitive<'a>> {
        self.kind.read(row, i)
    }

    fn json_sql(&self) -> String {
        self.kind.json_sql(&self.storage, &self.column())
    }
}

impl Kind {
    pub(super) fn sql_type(self) -> &'static str {
        match self {
            Self::Integer | Self::Boolean => "INTEGER",
            Self::String => "BLOB",
        }
    }

    pub(super) fn bind(self, value: &Value) -> Option<Bind<'_>> {
        match self {
            Self::Integer => value.as_i64().map(ValueRef::Integer),
            Self::Boolean => value
                .as_bool()
                .map(|boolean| ValueRef::Integer(i64::from(boolean))),
            Self::String => value.as_str().map(|text| ValueRef::Blob(text.as_bytes())),
        }
        .map(Bind)
    }

    pub(super) fn read<'a>(self, row: &'a Row<'_>, i: usize) -> Result<Primitive<'a>> {
        Ok(match (self, row.get_ref(i)?) {
            (Self::Integer, ValueRef::Integer(value)) => Primitive::Integer(value),
            (Self::Boolean, ValueRef::Integer(0)) => Primitive::Boolean(false),
            (Self::Boolean, ValueRef::Integer(1)) => Primitive::Boolean(true),
            (Self::String, ValueRef::Blob(value)) => Primitive::String(value),
            _ => return Err(invalid()),
        })
    }

    pub(super) fn json_sql(self, storage: &str, column: &str) -> String {
        let value = match self {
            Self::Integer => column.to_owned(),
            Self::Boolean => format!("json(CASE {column} WHEN 1 THEN 'true' ELSE 'false' END)"),
            Self::String => format!("CAST({column} AS TEXT)"),
        };
        format!("{},{value}", literal(storage))
    }
}

impl Layout {
    pub(super) fn storage_by_kind(&self, identity: &str, kind: Kind) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| field.id == identity && field.kind == kind)
            .map(|field| field.storage.as_str())
    }

    fn validate(&self) -> Result<()> {
        let stable_id = |id: &str| {
            id.len() == 64
                && id
                    .bytes()
                    .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
        };
        if !stable_id(&self.relation_id) || self.fields.is_empty() || self.fields.len() > 63 {
            return Err(invalid());
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for field in &self.fields {
            if !stable_id(&field.id)
                || field.storage.is_empty()
                || field.storage.contains('\0')
                || !ids.insert(&field.id)
                || !names.insert(&field.storage)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(super) fn table(&self, workload: &str) -> String {
        let scoped = hash(format!("{workload}\0{}", self.relation_id).as_bytes());
        format!("p_{scoped}")
    }

    pub(super) fn columns(&self) -> String {
        self.fields
            .iter()
            .map(Field::column)
            .collect::<Vec<_>>()
            .join(",")
    }

    pub(super) fn json_sql(&self) -> String {
        let projection = self
            .fields
            .iter()
            .map(Field::json_sql)
            .collect::<Vec<_>>()
            .join(",");
        format!("json_object({projection})")
    }

    pub(super) fn order_column(&self, name: &str) -> Option<String> {
        if name == "$key" {
            return Some("row_key".into());
        }
        self.fields
            .iter()
            .find(|field| field.storage == name)
            .map(Field::column)
    }

    pub(super) fn create_table(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        table: &str,
    ) -> Result<()> {
        self.validate()?;
        let name = literal(workload);
        let fields = self
            .fields
            .iter()
            .map(|field| {
                let column = field.column();
                let mut ddl = format!("{column} {} NOT NULL", field.sql_type());
                if field.kind == Kind::Boolean {
                    ddl.push_str(&format!(" CHECK({column} IN (0,1))"));
                }
                ddl
            })
            .collect::<Vec<_>>()
            .join(",");
        tx.execute_batch(&format!(
            "CREATE TABLE {table}(
               workload TEXT GENERATED ALWAYS AS ({name}) VIRTUAL,
               scope TEXT NOT NULL, row_key TEXT NOT NULL,
               visibility INTEGER NOT NULL CHECK(visibility=0), {fields},
               PRIMARY KEY(scope,row_key),
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             ) STRICT, WITHOUT ROWID;"
        ))?;
        Ok(())
    }

    fn install(&self, tx: &Transaction<'_>, workload: &str, relation: &str) -> Result<()> {
        let table = self.table(workload);
        self.create_table(tx, workload, &table)?;
        super::append_order::install_primitive_index(tx, workload, self)?;
        let name = literal(workload);
        let relation = literal(relation);
        tx.execute_batch(&format!(
            "CREATE INDEX {table}_visibility ON {table}(visibility,scope,row_key);
             CREATE TRIGGER {table}_no_json_insert BEFORE INSERT ON rows
             WHEN NEW.workload={name} AND NEW.relation={relation}
             BEGIN SELECT RAISE(ABORT,'Relation is stored in typed columns'); END;
             CREATE TRIGGER {table}_no_json_rekey BEFORE UPDATE OF workload,relation ON rows
             WHEN NEW.workload={name} AND NEW.relation={relation}
             BEGIN SELECT RAISE(ABORT,'Relation is stored in typed columns'); END;"
        ))?;
        Ok(())
    }

    pub(super) fn write(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        scope: &str,
        key: &str,
        row: &Map<String, Value>,
    ) -> Result<()> {
        self.write_table(tx, &self.table(workload), scope, key, row)
    }

    pub(super) fn write_table(
        &self,
        tx: &Transaction<'_>,
        table: &str,
        scope: &str,
        key: &str,
        row: &Map<String, Value>,
    ) -> Result<()> {
        if row.len() != self.fields.len() {
            return Err(invalid());
        }
        let mut values = Vec::with_capacity(self.fields.len() + 2);
        values.push(Bind(ValueRef::Text(scope.as_bytes())));
        values.push(Bind(ValueRef::Text(key.as_bytes())));
        for field in &self.fields {
            values.push(field.bind(row)?);
        }
        let columns = self.columns();
        let slots = vec!["?"; self.fields.len()].join(",");
        let assigns = self
            .fields
            .iter()
            .map(|field| {
                let name = field.column();
                format!("{name}=excluded.{name}")
            })
            .collect::<Vec<_>>()
            .join(",");
        tx.prepare_cached(&format!(
            "INSERT INTO {table}(scope,row_key,visibility,{columns}) VALUES (?,?,0,{slots})
             ON CONFLICT(scope,row_key) DO UPDATE SET {assigns}"
        ))?
        .execute(rusqlite::params_from_iter(values))?;
        Ok(())
    }

    pub(super) fn delete(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        scope: &str,
        key: &str,
    ) -> Result<()> {
        let table = self.table(workload);
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE scope=? AND row_key=?"))?
            .execute(params![scope, key])?;
        Ok(())
    }

    pub(super) fn read<'a>(&'a self, row: &'a Row<'_>, offset: usize) -> Result<Stored<'a>> {
        let fields = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, field)| Ok((field.storage.as_str(), field.read(row, offset + i)?)))
            .collect::<Result<Vec<_>>>()?;
        Ok(Stored::Primitive(fields))
    }

    pub(super) fn seek(
        &self,
        db: &Connection,
        workload: &str,
        scope: &str,
        key: &str,
    ) -> Result<Option<Map<String, Value>>> {
        let table = self.table(workload);
        let columns = self.columns();
        let mut stmt = db.prepare_cached(&format!(
            "SELECT {columns} FROM {table} WHERE scope=? AND row_key=? AND visibility=0"
        ))?;
        let mut rows = stmt.query(params![scope, key])?;
        rows.next()?
            .map(|row| self.read(row, 0)?.decode())
            .transpose()
    }

    pub(super) fn visit(
        &self,
        db: &Connection,
        workload: &str,
        scope: &str,
        mut read: impl FnMut(&str, Stored<'_>) -> Result<bool>,
    ) -> Result<bool> {
        let table = self.table(workload);
        let columns = self.columns();
        let mut stmt = db.prepare_cached(&format!(
            "SELECT row_key,{columns} FROM {table} WHERE visibility=0 AND scope=? ORDER BY row_key"
        ))?;
        let mut rows = stmt.query([scope])?;
        while let Some(row) = rows.next()? {
            if !read(super::row_storage::text(row, 0)?, self.read(row, 1)?)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_primitive_layout(
            workload TEXT NOT NULL, relation TEXT NOT NULL, descriptor TEXT NOT NULL,
            PRIMARY KEY(workload,relation)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_primitive_legacy(
            workload TEXT PRIMARY KEY, relations TEXT NOT NULL CHECK(json_valid(relations))
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn decode(encoded: &str) -> Result<Layout> {
    let layout: Layout = serde_json::from_str(encoded)?;
    layout.validate()?;
    Ok(layout)
}

pub(super) fn layouts(db: &Connection, workload: &str) -> Result<Vec<(String, Layout)>> {
    let mut statement = db.prepare_cached(
        "SELECT relation,descriptor FROM crr_primitive_layout WHERE workload=? ORDER BY relation",
    )?;
    let mut result = Vec::new();
    let mut cursor = statement.query([workload])?;
    while let Some(row) = cursor.next()? {
        result.push((
            row.get(0)?,
            decode(row.get_ref(1)?.as_str().map_err(Failure::internal)?)?,
        ));
    }
    Ok(result)
}

pub(super) fn lookup(db: &Connection, workload: &str, relation: &str) -> Result<Option<Layout>> {
    let mut stmt = db.prepare_cached(
        "SELECT descriptor FROM crr_primitive_layout WHERE workload=? AND relation=?",
    )?;
    let mut rows = stmt.query(params![workload, relation])?;
    rows.next()?
        .map(|row| decode(row.get_ref(0)?.as_str().map_err(Failure::internal)?))
        .transpose()
}

fn eligible_layouts(
    db: &Connection,
    workload: &str,
    program: &Program,
) -> Result<Vec<(String, Layout)>> {
    let mut layouts = program.checked_primitive_layouts()?;
    let text = super::locked_text::layouts(db, workload)?;
    let mixed = super::mixed_rows::layouts(db, workload)?;
    layouts.retain(|(relation, _)| {
        !mixed.contains_key(relation)
            && program
                .mixed_layout
                .as_ref()
                .is_none_or(|(name, _)| name != relation)
            && !text.iter().any(|(name, _)| name == relation)
            && program
                .text_layout
                .as_ref()
                .is_none_or(|(name, _)| name != relation)
    });
    Ok(layouts)
}

fn legacy_relations(db: &Connection, workload: &str) -> Result<Option<BTreeSet<String>>> {
    db.query_row(
        "SELECT relations FROM crr_primitive_legacy WHERE workload=?",
        [workload],
        |row| row.get::<_, String>(0),
    )
    .optional()?
    .map(|encoded| serde_json::from_str(&encoded).map_err(Failure::from))
    .transpose()
}

pub(super) fn install(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let next = eligible_layouts(tx, workload, program)?;
    if next.is_empty() {
        return Ok(());
    }
    let count: usize = tx.query_row("SELECT count(*) FROM crr_primitive_layout", [], |row| {
        row.get(0)
    })?;
    // The compatibility view is a compound SQLite query. Reserve its existing
    // trailing terms for the legacy, ballot, and reaction representations.
    if count + next.len() > 496 {
        return Err(Failure::new(
            409,
            "SQLite compatibility view is out of relation slots",
        ));
    }
    for (relation, layout) in next {
        layout.install(tx, workload, &relation)?;
        tx.execute(
            "INSERT INTO crr_primitive_layout VALUES(?,?,?)",
            params![workload, relation, serde_json::to_string(&layout)?],
        )?;
    }
    super::row_storage::refresh_view(tx)?;
    super::row_storage::mark_typed(tx, super::row_storage::TYPED_SCHEMA_VERSION)
}

pub(super) fn check(db: &Connection, workload: &str, program: &Program) -> Result<()> {
    let saved = layouts(db, workload)?;
    let legacy = legacy_relations(db, workload)?;
    if saved.is_empty() && legacy.is_none() {
        return Ok(());
    }
    let mut expected = eligible_layouts(db, workload, program)?;
    if let Some(legacy) = legacy {
        if legacy
            .iter()
            .any(|relation| program.plan["tables"].get(relation).is_none())
        {
            return Err(invalid());
        }
        expected.retain(|(name, _)| !legacy.contains(name));
    }
    if saved != expected {
        return Err(Failure::new(
            409,
            "A primitive layout change requires a checked migration",
        ));
    }
    for (relation, layout) in saved {
        let has_legacy: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rows WHERE workload=? AND relation=?)",
            params![workload, relation],
            |row| row.get(0),
        )?;
        if has_legacy {
            return Err(Failure::new(
                409,
                "A primitive relation contains legacy JSON rows",
            ));
        }
        let fields = layout.columns();
        let table = layout.table(workload);
        db.prepare_cached(&format!("SELECT {fields} FROM {table} LIMIT 0"))?;
    }
    Ok(())
}

impl super::Store {
    pub(crate) fn convert_typed_relation(
        &mut self,
        workload: &str,
        relation: &str,
        expected_digest: &str,
    ) -> Result<Value> {
        let refused = || {
            Failure::new(
                409,
                "Conversion requires the current installed public writer relation",
            )
        };
        let mut program = self.programs.get(workload).cloned().ok_or_else(refused)?;
        if program.digest != expected_digest
            || !program.compiled.all_rows_visible()
            || program.predict
            || program.observation.is_some()
            || program.embedding.is_some()
            || !program.child_bindings.is_empty()
            || program.plan["tables"][relation]["write"] != "writer"
        {
            return Err(refused());
        }

        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        if super::has_cfc_metadata(&tx)? {
            return Err(Failure::new(409, "Conversion requires an unlabeled store"));
        }
        let installed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM crr_installed_patterns WHERE name=?1 AND digest=?2)
             AND EXISTS(SELECT 1 FROM spaces WHERE workload=?1 AND scope='' AND plan_hash=?2)
             AND NOT EXISTS(SELECT 1 FROM spaces WHERE workload=?1 AND scope<>'')",
            params![workload, expected_digest],
            |row| row.get(0),
        )?;
        if !installed || super::transform::staged(&tx, workload)? {
            return Err(refused());
        }

        check(&tx, workload, &program)?;
        let existing: BTreeMap<_, _> = layouts(&tx, workload)?.into_iter().collect();
        let mut eligible: BTreeMap<_, _> = eligible_layouts(&tx, workload, &program)?
            .into_iter()
            .collect();
        let layout = eligible.remove(relation).ok_or_else(refused)?;
        if existing.contains_key(relation) {
            return Ok(serde_json::json!({
                "workload":workload, "relation":relation, "digest":expected_digest,
                "converted":false, "rows":0
            }));
        }
        let layout_count: usize =
            tx.query_row("SELECT count(*) FROM crr_primitive_layout", [], |row| {
                row.get(0)
            })?;
        if layout_count >= 496 {
            return Err(Failure::new(
                409,
                "SQLite compatibility view is out of relation slots",
            ));
        }
        layout.install(&tx, workload, relation)?;

        let mut copied = 0;
        {
            let mut select = tx.prepare(
                "SELECT row_key,body,(SELECT count(*) FROM json_each(body))
                 FROM rows WHERE workload=? AND scope='' AND relation=? ORDER BY row_key",
            )?;
            let mut rows = select.query(params![workload, relation])?;
            while let Some(row) = rows.next()? {
                let key = super::row_storage::text(row, 0)?;
                let source = super::row_storage::text(row, 1)?;
                let body: Map<String, Value> = serde_json::from_str(source)?;
                if body.len() != row.get::<_, usize>(2)?
                    || !program.compiled.valid_stored_row(relation, key, &body)
                {
                    return Err(Failure::new(
                        409,
                        "Invalid existing row for typed conversion",
                    ));
                }
                layout.write(&tx, workload, "", key, &body)?;
                copied += 1;
            }
        }
        let deleted = tx.execute(
            "DELETE FROM rows WHERE workload=? AND scope='' AND relation=?",
            params![workload, relation],
        )?;
        if copied == 0 || deleted != copied {
            return Err(Failure::new(409, "Conversion requires existing JSON rows"));
        }
        tx.execute(
            "INSERT INTO crr_primitive_layout VALUES(?,?,?)",
            params![workload, relation, serde_json::to_string(&layout)?],
        )?;
        let mut legacy = legacy_relations(&tx, workload)?.unwrap_or_default();
        legacy.extend(
            eligible
                .into_keys()
                .filter(|name| !existing.contains_key(name)),
        );
        legacy.remove(relation);
        tx.execute(
            "INSERT INTO crr_primitive_legacy VALUES(?,?)
             ON CONFLICT(workload) DO UPDATE SET relations=excluded.relations",
            params![workload, serde_json::to_string(&legacy)?],
        )?;
        super::row_storage::refresh_view(&tx)?;
        super::row_storage::mark_typed(&tx, super::row_storage::TYPED_SCHEMA_VERSION)?;
        check(&tx, workload, &program)?;
        program.install_windows(workload, &tx)?;
        tx.commit()?;

        self.programs.insert(workload.to_owned(), program);
        Ok(serde_json::json!({
            "workload":workload, "relation":relation, "digest":expected_digest,
            "converted":true, "rows":copied
        }))
    }
}

pub(super) struct Cutover {
    pub(super) rewritten: BTreeMap<String, (Layout, Layout)>,
    added: Vec<(String, Layout)>,
    legacy: Option<BTreeSet<String>>,
}

pub(super) fn cutover(
    tx: &Transaction<'_>,
    workload: &str,
    current: &Program,
    candidate: &Program,
) -> Result<Cutover> {
    check(tx, workload, current)?;
    let old = layouts(tx, workload)?;
    let operator_installed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_installed_patterns WHERE name=?)",
        [workload],
        |row| row.get(0),
    )?;
    let mut result = Cutover {
        rewritten: BTreeMap::new(),
        added: Vec::new(),
        legacy: None,
    };
    if old.is_empty() && !operator_installed {
        return Ok(result);
    }
    let mut legacy = legacy_relations(tx, workload)?.unwrap_or_default();
    let mut next: BTreeMap<_, _> = eligible_layouts(tx, workload, candidate)?
        .into_iter()
        .collect();
    for (relation, before) in old {
        let after = next.remove(&relation).ok_or_else(invalid)?;
        if after.relation_id != before.relation_id {
            return Err(invalid());
        }
        if before != after {
            result.rewritten.insert(relation, (before, after));
        }
    }
    for (relation, layout) in next {
        // An existing untyped relation belongs to its original representation.
        if current.plan["tables"].get(&relation).is_some() {
            if !operator_installed {
                return Err(invalid());
            }
            legacy.insert(relation);
        } else {
            result.added.push((relation, layout));
        }
    }
    if operator_installed && (!result.added.is_empty() || !legacy.is_empty()) {
        result.legacy = Some(legacy);
    }
    let count: usize = tx.query_row("SELECT count(*) FROM crr_primitive_layout", [], |row| {
        row.get(0)
    })?;
    if count + result.added.len() > 496 {
        return Err(Failure::new(
            409,
            "SQLite compatibility view is out of relation slots",
        ));
    }
    Ok(result)
}

impl Cutover {
    pub(super) fn finish(self, tx: &Transaction<'_>, workload: &str) -> Result<()> {
        if let Some(legacy) = self.legacy {
            tx.execute(
                "INSERT INTO crr_primitive_legacy VALUES(?,?)
                 ON CONFLICT(workload) DO UPDATE SET relations=excluded.relations",
                params![workload, serde_json::to_string(&legacy)?],
            )?;
        }
        if self.rewritten.is_empty() && self.added.is_empty() {
            return Ok(());
        }
        for (relation, layout) in self.added {
            layout.install(tx, workload, &relation)?;
            tx.execute(
                "INSERT INTO crr_primitive_layout VALUES(?,?,?)",
                params![workload, relation, serde_json::to_string(&layout)?],
            )?;
        }
        super::row_storage::refresh_view(tx)?;
        super::row_storage::mark_typed(tx, super::row_storage::TYPED_SCHEMA_VERSION)
    }
}

pub(super) fn rewrite(
    tx: &Transaction<'_>,
    workload: &str,
    relation: &str,
    layouts: &(Layout, Layout),
    mut transform: impl FnMut(&str, &str, Map<String, Value>) -> Result<(Map<String, Value>, u64)>,
) -> Result<(u64, u64)> {
    let (before, after) = layouts;
    let table = before.table(workload);
    let temporary = format!("{table}_upgrade");
    after.create_table(tx, workload, &temporary)?;
    let mut rewritten = 0;
    let mut retired = 0;
    {
        let mut select = tx.prepare(&format!(
            "SELECT scope,row_key,{} FROM {table} WHERE visibility=0 ORDER BY scope,row_key",
            before.columns(),
        ))?;
        let mut rows = select.query([])?;
        while let Some(row) = rows.next()? {
            let scope = super::row_storage::text(row, 0)?;
            let key = super::row_storage::text(row, 1)?;
            let (body, fields) = transform(scope, key, before.read(row, 2)?.decode()?)?;
            after.write_table(tx, &temporary, scope, key, &body)?;
            rewritten += 1;
            retired += fields;
        }
    }
    // The compatibility view references the old columns and is rebuilt after
    // every relation has its final descriptor.
    tx.execute_batch(&format!(
        "DROP VIEW IF EXISTS row_values;
         DROP TABLE {table};
         ALTER TABLE {temporary} RENAME TO {table};
         CREATE INDEX {table}_visibility ON {table}(visibility,scope,row_key);"
    ))?;
    tx.execute(
        "UPDATE crr_primitive_layout SET descriptor=?3 WHERE workload=?1 AND relation=?2",
        params![workload, relation, serde_json::to_string(after)?],
    )?;
    super::append_order::install_primitive_index(tx, workload, after)?;
    Ok((rewritten, retired))
}

pub(super) fn projection(db: &Connection) -> Result<String> {
    use std::fmt::Write;
    let mut result = String::new();
    let mut statement = db.prepare_cached(
        "SELECT workload,relation,descriptor FROM crr_primitive_layout ORDER BY workload,relation",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let workload = row.get_ref(0)?.as_str().map_err(Failure::internal)?;
        let relation = row.get_ref(1)?.as_str().map_err(Failure::internal)?;
        let layout = decode(row.get_ref(2)?.as_str().map_err(Failure::internal)?)?;
        if workload.contains('\0') || relation.contains('\0') {
            return Err(invalid());
        }
        let table = layout.table(workload);
        write!(
            result,
            " UNION ALL SELECT {},scope,{},row_key,{} FROM {table} WHERE visibility=0",
            literal(workload),
            literal(relation),
            layout.json_sql(),
        )
        .expect("write compatibility projection");
    }
    Ok(result)
}
