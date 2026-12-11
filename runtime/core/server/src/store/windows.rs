//! Reads the rows sufficient for verified, public, unfiltered view windows.

use std::collections::BTreeMap;

use commonfabric_core_engine::PublicWindow;
use rusqlite::{Connection, Row, Statement, StatementStatus, Transaction};
use serde_json::{Map, Value};

use super::{
    hash,
    locked_primitive::{Layout, literal},
};
use crate::Result;

#[derive(Clone)]
pub(super) struct WindowRead {
    pub(super) output: String,
    relation: String,
    index: Option<String>,
    select: String,
    typed: Option<Layout>,
}

impl WindowRead {
    pub(super) fn compile(
        workload: &str,
        window: PublicWindow,
        typed: Option<&Layout>,
    ) -> Option<Self> {
        if workload.contains('\0')
            || window.table.contains('\0')
            || super::row_storage::fixed_ballot(workload, &window.table)
        {
            return None;
        }
        let (table, body, predicate, index_keys, index_filter) = if let Some(layout) = typed {
            (
                layout.table(workload),
                layout.columns(),
                "visibility=0".into(),
                "visibility,scope",
                String::new(),
            )
        } else {
            let predicate = format!(
                "workload={} AND relation={}",
                literal(workload),
                literal(&window.table)
            );
            (
                "rows".into(),
                "body".into(),
                predicate.clone(),
                "scope",
                format!(" WHERE {predicate}"),
            )
        };
        let mut select =
            format!("SELECT row_key,{body} FROM {table} WHERE {predicate} AND scope=?1");
        let mut index = None;
        if let Some(limit) = window.limit {
            let mut terms = Vec::new();
            for (field, descending) in window.order {
                let value = if let Some(layout) = typed {
                    layout.order_column(&field)?
                } else if field == "$key" {
                    "row_key".to_owned()
                } else {
                    if field.is_empty()
                        || !field
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    {
                        return None;
                    }
                    format!("json_extract(body,'$.\"{field}\"')")
                };
                terms.push(format!(
                    "{value} {}",
                    if descending { "DESC" } else { "ASC" }
                ));
            }
            terms.push("row_key ASC".to_owned());
            let order = terms.join(", ");
            let identity = if typed.is_some() {
                format!("{table} {predicate} ORDER BY {order}")
            } else {
                format!("{predicate} ORDER BY {order}")
            };
            let index_name = hash(identity.as_bytes());
            index = Some(format!(
                "CREATE INDEX IF NOT EXISTS window_{index_name} ON {table}({index_keys},{order}){index_filter}"
            ));
            select.push_str(&format!(" ORDER BY {order} LIMIT {limit}"));
        }
        Some(Self {
            relation: window.table,
            output: window.output,
            index,
            select,
            typed: typed.cloned(),
        })
    }

    fn read(&self, row: &Row<'_>) -> Result<Value> {
        if let Some(layout) = &self.typed {
            return Ok(Value::Object(layout.read(row, 1)?.decode()?));
        }
        Ok(serde_json::from_str(super::row_storage::text(row, 1)?)?)
    }

    fn read_rows(
        &self,
        statement: &mut Statement<'_>,
        scope: &str,
        rows: &mut Map<String, Value>,
    ) -> Result<usize> {
        let mut cursor = statement.query([scope])?;
        let mut decoded = 0;
        while let Some(row) = cursor.next()? {
            rows.insert(row.get(0)?, self.read(row)?);
            decoded += 1;
        }
        Ok(decoded)
    }

    pub(super) fn install(&self, db: &Connection) -> Result<()> {
        if let Some(sql) = &self.index {
            db.execute(sql, [])?;
        }
        Ok(())
    }
}

pub(super) fn load(tx: &Transaction<'_>, scope: &str, windows: &[WindowRead]) -> Result<Value> {
    let mut tables = BTreeMap::<&str, Map<String, Value>>::new();
    for window in windows {
        let mut stmt = tx.prepare_cached(&window.select)?;
        window.read_rows(
            &mut stmt,
            scope,
            tables.entry(&window.relation).or_default(),
        )?;
    }
    Ok(serde_json::to_value(tables)?)
}

pub(super) struct WindowCost {
    pub decoded: usize,
    pub steps: i32,
    pub fullscan: i32,
    pub sorts: i32,
    pub page_hits: u32,
    pub page_misses: u32,
}

/// Measures the same row decoder and statement used by a normal window read.
pub(super) fn load_export(
    tx: &Transaction<'_>,
    scope: &str,
    window: &WindowRead,
) -> Result<(Value, WindowCost)> {
    let mut stmt = tx.prepare_cached(&window.select)?;
    stmt.reset_status(StatementStatus::VmStep);
    stmt.reset_status(StatementStatus::FullscanStep);
    stmt.reset_status(StatementStatus::Sort);
    let before = commonfabric_core_store::binding::page_counts(tx)?;
    let mut rows = Map::new();
    let decoded = window.read_rows(&mut stmt, scope, &mut rows)?;
    let after = commonfabric_core_store::binding::page_counts(tx)?;
    let cost = WindowCost {
        decoded,
        steps: stmt.get_status(StatementStatus::VmStep),
        fullscan: stmt.get_status(StatementStatus::FullscanStep),
        sorts: stmt.get_status(StatementStatus::Sort),
        page_hits: after.hits.wrapping_sub(before.hits),
        page_misses: after.misses.wrapping_sub(before.misses),
    };
    Ok((serde_json::json!({&window.relation: rows}), cost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Program, Store, batch_tests::TempDirectory, snapshot};
    use rusqlite::params;
    use serde_json::json;
    use std::path::Path;

    fn historical_board(path: &Path) -> Store {
        let artifact: Value = serde_json::from_str(include_str!(
            "../../../../../row-patterns/playable/history/topics-v2.json"
        ))
        .unwrap();
        let plan = artifact["plan"].clone();
        Store::open(
            path,
            [("topics".into(), Program::load(plan, false, false).unwrap())].into(),
        )
        .unwrap()
    }

    #[test]
    fn bound_export_refuses_a_different_installed_plan_digest() {
        let temporary = TempDirectory::new();
        let plan = serde_json::from_str(crate::TOPICS_PLAN).unwrap();
        let program = Program::load(plan, false, false).unwrap();
        let mut store = Store::open(
            &temporary.0.join("bound.sqlite"),
            [("topics".into(), program)].into(),
        )
        .unwrap();
        let digest = store.programs["topics"].digest.clone();
        assert!(
            store
                .public_export("topics", "topics", &digest, "reader", false)
                .is_ok()
        );
        assert!(
            store
                .public_export("topics", "comments", &digest, "reader", false)
                .is_err()
        );
        assert!(
            store
                .public_export("topics", "topics", "stale-digest", "reader", false)
                .is_err()
        );
    }

    #[test]
    fn indexed_board_window_matches_recomputation_with_constant_statement_steps() {
        let mut costs = Vec::new();
        for size in [100, 1_000, 10_000] {
            let temp = TempDirectory::new();
            let path = temp.0.join("window.sqlite");
            let mut store = historical_board(&path);
            store.read("topics", "reader", None).unwrap();
            let tx = store.db.transaction().unwrap();
            {
                let mut insert = tx
                    .prepare("INSERT INTO rows VALUES ('topics','','topics',?,?)")
                    .unwrap();
                for n in 0..size {
                    let body = json!({"title":format!("Topic {n}"),"body":"","number":n/2,"issuer":"writer"});
                    insert
                        .execute(params![format!("[{n}]"), body.to_string()])
                        .unwrap();
                }
            }
            tx.execute("UPDATE spaces SET revision=1 WHERE workload='topics'", [])
                .unwrap();
            tx.commit().unwrap();
            drop(store);
            let mut store = historical_board(&path);
            let expected = {
                let tx = store.db.transaction().unwrap();
                let rows = snapshot(&tx, "topics", "").unwrap();
                store.programs["topics"].compiled.evaluate(
                    json!({"op":"read","snapshot":rows,"actor":{"id":"reader","role":"writer"}}),
                )["view"]
                    .clone()
            };
            let read = store.read("topics", "reader", None).unwrap().reply;
            assert_eq!(read["view"], expected);
            let windows = store.programs["topics"].windows.as_ref().unwrap();
            let window = windows.iter().find(|w| w.relation == "topics").unwrap();
            let sql = &window.select;
            let mut plan = store
                .db
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let explain = plan
                .query_map([""], |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(explain.iter().any(|s| s.contains("window_")), "{explain:?}");
            let mut cold =
                Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .unwrap();
            let tx = cold.transaction().unwrap();
            let (rows, cost) = load_export(&tx, "", window).unwrap();
            assert_eq!(rows["topics"].as_object().unwrap().len(), 50);
            assert_eq!(cost.decoded, 50);
            assert_eq!((cost.fullscan, cost.sorts), (0, 0));
            assert!(
                (1..=2 * 50 + 8).contains(&cost.page_misses),
                "cold pages at {size}: {}",
                cost.page_misses
            );
            let (again, warm) = load_export(&tx, "", window).unwrap();
            assert_eq!(rows, again);
            assert_eq!(warm.page_misses, 0);
            eprintln!(
                "{size} topics: {} decoded, {} cold page misses, {} warm page hits, {} VM steps",
                cost.decoded, cost.page_misses, warm.page_hits, cost.steps
            );
            costs.push(cost.steps);
        }
        assert!(costs.windows(2).all(|pair| pair[0] == pair[1]), "{costs:?}");
        eprintln!("Topics first 50, SQLite statement steps at 100/1000/10000: {costs:?}");
    }
}
