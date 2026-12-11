//! Registry for hybrid JSON and fixed-column public issuer rows.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    Program,
    locked_primitive::{Kind, literal},
    row_storage::{self, Stored},
};
use crate::{Failure, Result};

pub(super) const SCHEMA_VERSION: u32 = 2;
const LEGACY_WORKLOAD: &str = "lunch_poll";

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    pub(super) storage: String,
    pub(super) column: String,
    pub(super) kind: Kind,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    pub(super) relation_id: String,
    pub(super) fields: Vec<Field>,
}

impl Field {
    fn sql_column(&self) -> String {
        format!("\"{}\"", self.column)
    }
}

fn invalid() -> Failure {
    Failure::new(409, "Invalid checked mixed issuer layout")
}

impl Layout {
    pub(super) fn checked(relation_id: String, mut fields: Vec<Field>) -> Result<Self> {
        fields.sort_by(|left, right| left.storage.cmp(&right.storage));
        let layout = Self {
            relation_id,
            fields,
        };
        layout.validate()?;
        Ok(layout)
    }

    fn validate(&self) -> Result<()> {
        let mut columns = BTreeSet::new();
        let mut storage = BTreeSet::new();
        if self.relation_id.len() != 64
            || !self
                .relation_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || self.fields.is_empty()
            || self.fields.len() > 16
            || self.fields.iter().any(|field| {
                let column = field.column.to_ascii_lowercase();
                field.storage.is_empty()
                    || field.storage.contains('\0')
                    || column.is_empty()
                    || column.len() > 64
                    || !column
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || !column.as_bytes()[0].is_ascii_lowercase()
                    || matches!(column.as_str(), "scope" | "row_key" | "workload")
                    || !columns.insert(column)
                    || !storage.insert(&field.storage)
            })
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn table(&self) -> String {
        format!("r_{}", self.relation_id)
    }

    pub(super) fn columns(&self) -> String {
        self.fields
            .iter()
            .map(Field::sql_column)
            .collect::<Vec<_>>()
            .join(",")
    }

    pub(super) fn read<'a>(&'a self, row: &'a Row<'_>, offset: usize) -> Result<Stored<'a>> {
        Ok(Stored::Primitive(
            self.fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    Ok((
                        field.storage.as_str(),
                        field.kind.read(row, offset + index)?,
                    ))
                })
                .collect::<Result<_>>()?,
        ))
    }

    pub(super) fn write(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        relation: &str,
        scope: &str,
        key: &str,
        row: &Map<String, Value>,
    ) -> Result<bool> {
        if row.len() != self.fields.len() {
            return Ok(false);
        }
        let Some(values) = self
            .fields
            .iter()
            .map(|field| field.kind.bind(row.get(&field.storage)?))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(false);
        };
        row_storage::delete_json(tx, workload, scope, relation, key)?;
        let table = self.table();
        let columns = self.columns();
        let slots = vec!["?"; values.len() + 2].join(",");
        let assign = self
            .fields
            .iter()
            .map(|field| {
                let column = field.sql_column();
                format!("{column}=excluded.{column}")
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&scope, &key];
        args.extend(values.iter().map(|value| value as &dyn rusqlite::ToSql));
        tx.prepare_cached(&format!(
            "INSERT INTO {table}(scope,row_key,{columns}) VALUES ({slots})
             ON CONFLICT(scope,row_key) DO UPDATE SET {assign}"
        ))?
        .execute(params_from_iter(args))?;
        row_storage::mark_typed(tx, SCHEMA_VERSION)?;
        Ok(true)
    }

    fn install(
        &self,
        db: &Connection,
        workload: &str,
        relation: &str,
        retained: bool,
    ) -> Result<()> {
        let table = self.table();
        let fields = self
            .fields
            .iter()
            .map(|field| format!("{} {} NOT NULL", field.sql_column(), field.kind.sql_type()))
            .collect::<Vec<_>>()
            .join(",");
        let workload_literal = literal(workload);
        db.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (
                workload TEXT GENERATED ALWAYS AS ({workload_literal}) VIRTUAL,
                scope TEXT NOT NULL, row_key TEXT NOT NULL, {fields},
                PRIMARY KEY(scope,row_key),
                FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             ) STRICT, WITHOUT ROWID;"
        ))?;
        row_storage::install_single_copy_guards(db, workload, relation, &table, retained)
    }
}

fn retained(periodic: bool) -> Result<Layout> {
    let id = if periodic {
        "1bcc715b5bf902958804e28f2c3ad371db173cdf3e4901914f01cadb67c2ee75"
    } else {
        "d7a893232a360c6b2556614de8a066c2d8eeb618f288caa6fea51d7c64493757"
    };
    let mut fields = vec![
        ("issuer", "issuer", Kind::String),
        ("optionId", "option_id", Kind::String),
        ("color", "color", Kind::String),
    ];
    if periodic {
        fields.extend([
            ("day", "day", Kind::Integer),
            ("round", "round", Kind::Integer),
        ]);
    }
    Layout::checked(
        id.into(),
        fields
            .into_iter()
            .map(|(storage, column, kind)| Field {
                storage: storage.into(),
                column: column.into(),
                kind,
            })
            .collect(),
    )
}

pub(super) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_mixed_issuer_layout(
           workload TEXT NOT NULL, relation TEXT NOT NULL, descriptor TEXT NOT NULL,
           PRIMARY KEY(workload,relation)
         ) STRICT, WITHOUT ROWID;",
    )?;
    // Historical databases already have these tables but did not carry layout metadata.
    for (relation, periodic) in [("votes", false), ("periodVotes", true)] {
        let layout = retained(periodic)?;
        if let Some(held) = lookup(db, LEGACY_WORKLOAD, relation)? {
            if held != layout {
                return Err(invalid());
            }
            continue;
        }
        if periodic
            && !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)
                 OR EXISTS(SELECT 1 FROM spaces WHERE workload=?2)",
                params![layout.table(), LEGACY_WORKLOAD],
                |row| row.get::<_, bool>(0),
            )?
        {
            continue;
        }
        layout.install(db, LEGACY_WORKLOAD, relation, true)?;
        db.execute(
            "INSERT OR IGNORE INTO crr_mixed_issuer_layout VALUES(?,?,?)",
            params![LEGACY_WORKLOAD, relation, serde_json::to_string(&layout)?],
        )?;
    }
    Ok(())
}

pub(super) fn install_program(db: &Connection, workload: &str, program: &Program) -> Result<()> {
    for (relation, held) in layouts(db, workload)? {
        if workload == LEGACY_WORKLOAD && matches!(relation.as_str(), "votes" | "periodVotes") {
            continue;
        }
        if program
            .mixed_layout
            .as_ref()
            .is_none_or(|(name, layout)| name != &relation || layout != &held)
        {
            return Err(Failure::new(
                409,
                "A mixed issuer layout requires a checked migration",
            ));
        }
    }
    let Some((relation, layout)) = &program.mixed_layout else {
        return Ok(());
    };
    if let Some(existing) = lookup(db, workload, relation)? {
        return if &existing == layout {
            Ok(())
        } else {
            Err(Failure::new(
                409,
                "A mixed issuer layout requires a checked migration",
            ))
        };
    }
    if super::locked_primitive::lookup(db, workload, relation)?.is_some()
        || super::locked_text::lookup(db, workload, relation)?.is_some()
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?)",
            [layout.table()],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(Failure::new(
            409,
            "An existing physical layout requires a checked migration",
        ));
    }
    layout.install(db, workload, relation, false)?;
    db.execute(
        "INSERT INTO crr_mixed_issuer_layout VALUES(?,?,?)",
        params![workload, relation, serde_json::to_string(layout)?],
    )?;
    row_storage::refresh_view(db)
}

fn decode(text: &str) -> Result<Layout> {
    let layout: Layout = serde_json::from_str(text)?;
    layout.validate()?;
    Ok(layout)
}

pub(super) fn lookup(db: &Connection, workload: &str, relation: &str) -> Result<Option<Layout>> {
    db.prepare_cached(
        "SELECT descriptor FROM crr_mixed_issuer_layout WHERE workload=? AND relation=?",
    )?
    .query_row(params![workload, relation], |row| row.get::<_, String>(0))
    .optional()?
    .as_deref()
    .map(decode)
    .transpose()
}

pub(super) fn layouts(db: &Connection, workload: &str) -> Result<BTreeMap<String, Layout>> {
    let mut stmt = db.prepare_cached(
        "SELECT relation,descriptor FROM crr_mixed_issuer_layout WHERE workload=? ORDER BY relation"
    )?;
    let mut rows = stmt.query([workload])?;
    let mut layouts = BTreeMap::new();
    while let Some(row) = rows.next()? {
        layouts.insert(row.get(0)?, decode(row_storage::text(row, 1)?)?);
    }
    Ok(layouts)
}

pub(super) fn projection(db: &Connection) -> Result<String> {
    use std::fmt::Write as _;
    let mut stmt = db.prepare_cached(
        "SELECT workload,relation,descriptor FROM crr_mixed_issuer_layout ORDER BY workload,relation"
    )?;
    let mut rows = stmt.query([])?;
    let mut sql = String::new();
    while let Some(row) = rows.next()? {
        let workload = literal(row_storage::text(row, 0)?);
        let relation = literal(row_storage::text(row, 1)?);
        let layout = decode(row_storage::text(row, 2)?)?;
        let fields = layout
            .fields
            .iter()
            .map(|field| field.kind.json_sql(&field.storage, &field.sql_column()))
            .collect::<Vec<_>>()
            .join(",");
        let table = layout.table();
        write!(sql, " UNION ALL SELECT {workload},scope,{relation},row_key,json_object({fields}) FROM {table}")
            .expect("write row_values definition");
    }
    Ok(sql)
}
