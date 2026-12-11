//! Field-locked physical layouts for the authorized public text-row path.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Program, row_storage::Stored};
use crate::{Failure, Result};

const FAB: &str = "fabrichat";
pub(super) const REACTIONS: &str = "reactions";
const PUBLIC: i64 = 0;

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    relation_id: String,
    fields: Vec<String>,
    message_field: String,
}

fn invalid() -> Failure {
    Failure::new(409, "Invalid checked text layout")
}

impl Layout {
    pub(super) fn checked(
        relation_id: String,
        mut fields: Vec<String>,
        message_field: &str,
    ) -> Result<Self> {
        fields.sort_unstable();
        let layout = Self {
            relation_id,
            fields,
            message_field: message_field.into(),
        };
        layout.validate()?;
        Ok(layout)
    }

    fn validate(&self) -> Result<()> {
        let id = &self.relation_id;
        let valid_field = |field: &String| {
            !field.is_empty()
                && field.len() <= 64
                && field
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        };
        let folded: std::collections::BTreeSet<_> = self
            .fields
            .iter()
            .map(|field| field.to_ascii_lowercase())
            .collect();
        if id.len() != 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || self.fields.is_empty()
            || self.fields.len() > 16
            || folded.len() != self.fields.len()
            || !self.fields.iter().all(valid_field)
            || !self.fields.contains(&self.message_field)
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn table(&self) -> String {
        format!("r_{}", self.relation_id)
    }

    fn index(&self) -> String {
        format!("r_{}_visibility_message", self.relation_id)
    }

    fn columns(&self) -> String {
        self.fields
            .iter()
            .map(|field| format!("f_{field}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    fn read<'a>(&'a self, row: &'a Row<'_>, start: usize) -> Result<Stored<'a>> {
        let fields = self
            .fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let bytes = row
                    .get_ref(start + index)?
                    .as_blob()
                    .map_err(Failure::internal)?;
                Ok((field.as_str(), bytes))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Stored::LockedText(fields))
    }

    pub(super) fn write(
        &self,
        tx: &Transaction<'_>,
        scope: &str,
        key: &str,
        row: &Map<String, Value>,
    ) -> Result<bool> {
        let values: Option<Vec<&[u8]>> = self
            .fields
            .iter()
            .map(|field| row.get(field)?.as_str().map(str::as_bytes))
            .collect();
        let Some(values) = values.filter(|values| values.len() == row.len()) else {
            return Ok(false);
        };
        super::row_storage::delete_json(tx, FAB, scope, REACTIONS, key)?;
        let table = self.table();
        let columns = self.columns();
        let assignments = self
            .fields
            .iter()
            .map(|field| format!("f_{field}=excluded.f_{field}"))
            .collect::<Vec<_>>()
            .join(",");
        let slots = vec!["?"; 3 + self.fields.len()].join(",");
        let mut parameters: Vec<&dyn rusqlite::ToSql> = vec![&scope, &key, &PUBLIC];
        parameters.extend(values.iter().map(|value| value as &dyn rusqlite::ToSql));
        tx.prepare_cached(&format!(
            "INSERT INTO {table}(scope,row_key,visibility,{columns}) VALUES ({slots})
             ON CONFLICT(scope,row_key) DO UPDATE SET {assignments}",
        ))?
        .execute(params_from_iter(parameters))?;
        super::row_storage::mark_typed(tx, super::row_storage::TYPED_SCHEMA_VERSION)?;
        Ok(true)
    }

    pub(super) fn delete(&self, tx: &Transaction<'_>, scope: &str, key: &str) -> Result<()> {
        let table = self.table();
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE scope=? AND row_key=?"))?
            .execute(params![scope, key])?;
        Ok(())
    }

    pub(super) fn seek(
        &self,
        db: &Connection,
        scope: &str,
        key: &str,
    ) -> Result<Option<Map<String, Value>>> {
        let mut statement = db.prepare_cached(&format!(
            "SELECT {} FROM {} WHERE scope=? AND row_key=? AND visibility=?",
            self.columns(),
            self.table(),
        ))?;
        let mut rows = statement.query(params![scope, key, PUBLIC])?;
        rows.next()?
            .map(|row| self.read(row, 0)?.decode())
            .transpose()
    }

    fn message_select(&self) -> String {
        format!(
            "SELECT row_key,{} FROM {} INDEXED BY {}
             WHERE visibility=? AND scope=? AND f_{}=?",
            self.columns(),
            self.table(),
            self.index(),
            self.message_field,
        )
    }

    pub(super) fn visit(
        &self,
        db: &Connection,
        scope: &str,
        messages: Option<&[&String]>,
        mut read: impl FnMut(&str, Stored<'_>) -> Result<bool>,
    ) -> Result<bool> {
        let table = self.table();
        let index = self.index();
        let fields = self.columns();
        if let Some(messages) = messages {
            let mut query = db.prepare_cached(&self.message_select())?;
            // Thread and room admission supply these message identifiers.
            for id in messages {
                let mut rows = query.query(params![PUBLIC, scope, id.as_bytes()])?;
                while let Some(row) = rows.next()? {
                    if !read(super::row_storage::text(row, 0)?, self.read(row, 1)?)? {
                        return Ok(false);
                    }
                }
            }
        } else {
            let mut query = db.prepare_cached(&format!(
                "SELECT row_key,{fields} FROM {table} INDEXED BY {index} WHERE visibility=? AND scope=?",
            ))?;
            let mut rows = query.query(params![PUBLIC, scope])?;
            while let Some(row) = rows.next()? {
                if !read(super::row_storage::text(row, 0)?, self.read(row, 1)?)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn install(&self, db: &Connection) -> Result<()> {
        let table = self.table();
        let index = self.index();
        let message = &self.message_field;
        let fields = self
            .fields
            .iter()
            .map(|field| format!("f_{field} BLOB NOT NULL"))
            .collect::<Vec<_>>()
            .join(",");
        db.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (
                workload TEXT GENERATED ALWAYS AS ('fabrichat') VIRTUAL,
                scope TEXT NOT NULL, row_key TEXT NOT NULL,
                visibility INTEGER NOT NULL CHECK(visibility=0), {fields},
                PRIMARY KEY(scope,row_key),
                FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             ) STRICT, WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS {index} ON {table}(visibility,scope,f_{message},row_key);
             "
        ))?;
        super::row_storage::install_single_copy_guards(db, FAB, REACTIONS, &table)
    }
}

pub(super) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_locked_text_layout(
            workload TEXT NOT NULL, relation TEXT NOT NULL, descriptor TEXT NOT NULL,
            PRIMARY KEY(workload,relation)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn install_program(db: &Connection, workload: &str, program: &Program) -> Result<()> {
    if workload != FAB {
        return Ok(());
    }
    let current = lookup(db, FAB, REACTIONS)?;
    let next = program.checked_public_text_layout(REACTIONS, "messageId")?;
    if let Some(held) = current {
        if next.as_ref() != Some(&held) {
            return Err(Failure::new(
                409,
                "An installed typed layout requires a checked migration",
            ));
        }
        return Ok(());
    }
    let Some(next) = next else { return Ok(()) };
    next.install(db)?;
    db.execute(
        "INSERT INTO crr_locked_text_layout VALUES(?,?,?)",
        params![FAB, REACTIONS, serde_json::to_string(&next)?],
    )?;
    super::row_storage::refresh_view(db)
}

pub(super) fn eligible(workload: &str, relation: &str) -> bool {
    workload == FAB && relation == REACTIONS
}

pub(super) fn lookup(db: &Connection, workload: &str, relation: &str) -> Result<Option<Layout>> {
    if !eligible(workload, relation) {
        return Ok(None);
    }
    let text: Option<String> = db
        .prepare_cached(
            "SELECT descriptor FROM crr_locked_text_layout WHERE workload=? AND relation=?",
        )?
        .query_row(params![workload, relation], |row| row.get(0))
        .optional()?;
    text.map(|text| {
        let layout: Layout = serde_json::from_str(&text)?;
        layout.validate()?;
        Ok(layout)
    })
    .transpose()
}

pub(super) fn projection(db: &Connection) -> Result<String> {
    let Some(layout) = lookup(db, FAB, REACTIONS)? else {
        return Ok(String::new());
    };
    let table = layout.table();
    let fields = layout
        .fields
        .iter()
        .map(|field| format!("'{field}',CAST(f_{field} AS TEXT)"))
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!(
        " UNION ALL SELECT 'fabrichat',scope,'reactions',row_key,json_object({fields}) FROM {table} WHERE visibility=0",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::StatementStatus;
    use serde_json::json;

    const ID: &str = "f512c5101d95c2f9d0a8c4705d0ccb400ad6e843144fbcb69a97cf10fd2557ba";

    fn checked_program(issuer_only: bool) -> Program {
        let read = if issuer_only { "issuer" } else { "all" };
        let plan = json!({
            "tables":{"reactions":{"read":read,"write":"issuer","fields":{
                "issuer":"string","messageId":"string","glyph":"string"
            }}},
            "events":{},"view":{}
        });
        let lock = json!({"format":1,"lineage":"fixture","revision":1,"relations":[{
            "id":ID,"name":"reactions","read":read,"write":"issuer","fields":[
                {"id":"1".repeat(64),"name":"author","storage":"issuer","type":"string"},
                {"id":"2".repeat(64),"name":"messageId","storage":"messageId","type":"string"},
                {"id":"3".repeat(64),"name":"emoji","storage":"glyph","type":"string"},
            ]
        }]});
        Program::load(plan, false, false)
            .unwrap()
            .with_field_lock(&lock.to_string())
            .unwrap()
    }

    fn database(program: &Program) -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA user_version=2;
             CREATE TABLE spaces(workload TEXT, scope TEXT, PRIMARY KEY(workload,scope));
             CREATE TABLE rows(
                workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL,
                row_key TEXT NOT NULL, body TEXT NOT NULL,
                PRIMARY KEY(workload,scope,relation,row_key),
                FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             INSERT INTO spaces VALUES ('fabrichat','selected'),('fabrichat','other');",
        )
        .unwrap();
        super::super::row_storage::install(&db).unwrap();
        super::super::fabrichat_reactions::install(&db).unwrap();
        let tx = db.transaction().unwrap();
        install_program(&tx, FAB, program).unwrap();
        tx.commit().unwrap();
        db
    }

    #[test]
    fn only_checked_public_layouts_materialize_physical_storage_names() {
        let restricted = database(&checked_program(true));
        assert!(lookup(&restricted, FAB, REACTIONS).unwrap().is_none());
        let checked = database(&checked_program(false));
        let layout = lookup(&checked, FAB, REACTIONS).unwrap().unwrap();
        assert_eq!(layout.table(), format!("r_{ID}"));
        assert_eq!(layout.columns(), "f_glyph,f_issuer,f_messageId");
        let refused = checked.unchecked_transaction().unwrap();
        assert!(install_program(&refused, FAB, &checked_program(true)).is_err());
    }

    #[test]
    fn public_typed_index_seeks_only_selected_room_keys_at_both_sizes() {
        let mut measurements = Vec::new();
        for size in [100, 10_000] {
            let mut db = database(&checked_program(false));
            let layout = lookup(&db, FAB, REACTIONS).unwrap().unwrap();
            let tx = db.transaction().unwrap();
            for index in 0..size {
                let body = json!({
                    "issuer":"writer","glyph":"heart","messageId":format!("noise-{index}"),
                });
                assert!(
                    layout
                        .write(
                            &tx,
                            "selected",
                            &format!("noise-{index}"),
                            body.as_object().unwrap()
                        )
                        .unwrap()
                );
            }
            let selected = "message".to_owned();
            for (scope, key) in [("selected", "typed"), ("other", "private-to-other-room")] {
                let body = json!({"issuer":"writer","glyph":"heart","messageId":selected});
                assert!(
                    layout
                        .write(&tx, scope, key, body.as_object().unwrap())
                        .unwrap()
                );
            }
            tx.execute(
                "INSERT INTO rows VALUES('fabrichat','selected','reactions','old',?)",
                [json!({"issuer":"legacy","glyph":"heart","messageId":selected}).to_string()],
            )
            .unwrap();
            tx.commit().unwrap();

            let tx = db.transaction().unwrap();
            let mut returned = Vec::new();
            super::super::row_storage::visit_fabrichat_reactions(
                &tx,
                "selected",
                Some(&[&selected]),
                |id, row| {
                    assert_eq!(row.decode()?["messageId"], selected);
                    returned.push(id.to_owned());
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(returned, ["old", "typed"]);
            let explain: String = tx
                .query_row(
                    &format!("EXPLAIN QUERY PLAN {}", layout.message_select()),
                    params![PUBLIC, "selected", selected.as_bytes()],
                    |row| row.get(3),
                )
                .unwrap();
            assert!(explain.contains(&layout.index()), "{explain}");
            assert!(
                explain.contains("visibility=? AND scope=? AND f_messageId=?"),
                "{explain}"
            );
            let mut query = tx.prepare(&layout.message_select()).unwrap();
            let rows = query
                .query_map(params![PUBLIC, "selected", selected.as_bytes()], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(rows, ["typed"]);
            let steps = query.get_status(StatementStatus::VmStep);
            let scan = query.get_status(StatementStatus::FullscanStep);
            assert_eq!(scan, 0);
            eprintln!(
                "{size} unrelated reactions: typed index {steps} VM steps, one decoded typed row"
            );
            measurements.push(steps);
        }
        assert_eq!(measurements[0], measurements[1]);
    }
}
