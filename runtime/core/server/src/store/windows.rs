//! Reads the rows sufficient for verified, public, unfiltered view windows.

use std::collections::BTreeMap;

use commonfabric_core_engine::PublicWindow;
use rusqlite::{Connection, Transaction};
use serde_json::{Map, Value};

use super::hash;
use crate::Result;

#[derive(Clone)]
pub(super) struct WindowRead {
    pub(super) output: String,
    relation: String,
    index: Option<String>,
    select: String,
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

impl WindowRead {
    pub(super) fn compile(workload: &str, window: PublicWindow) -> Option<Self> {
        if workload.contains('\0')
            || window.table.contains('\0')
            || super::row_storage::typed(workload, &window.table)
        {
            return None;
        }
        let predicate = format!(
            "workload={} AND relation={}",
            literal(workload),
            literal(&window.table)
        );
        let mut select = format!("SELECT row_key,body FROM rows WHERE {predicate} AND scope=?1");
        let mut index = None;
        if let Some(limit) = window.limit {
            let mut terms = Vec::new();
            for (field, descending) in window.order {
                let value = if field == "$key" {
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
            let index_name = hash(format!("{predicate} ORDER BY {order}").as_bytes());
            index = Some(format!(
                "CREATE INDEX IF NOT EXISTS window_{index_name} ON rows(scope,{order}) WHERE {predicate}"
            ));
            select.push_str(&format!(" ORDER BY {order} LIMIT {limit}"));
        }
        Some(Self {
            relation: window.table,
            output: window.output,
            index,
            select,
        })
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
        let mut cursor = stmt.query([scope])?;
        let rows = tables.entry(&window.relation).or_default();
        while let Some(row) = cursor.next()? {
            let body: String = row.get(1)?;
            rows.insert(row.get(0)?, serde_json::from_str(&body)?);
        }
    }
    Ok(serde_json::to_value(tables)?)
}

/// Captures counts from the same statement that loads an exported window.
pub(super) fn load_export(
    tx: &Transaction<'_>,
    scope: &str,
    window: &WindowRead,
) -> Result<(Value, usize, i32, i32)> {
    use rusqlite::StatementStatus;
    let mut stmt = tx.prepare_cached(&window.select)?;
    stmt.reset_status(StatementStatus::VmStep);
    stmt.reset_status(StatementStatus::FullscanStep);
    let mut rows = Map::new();
    {
        let mut cursor = stmt.query([scope])?;
        while let Some(row) = cursor.next()? {
            let body: String = row.get(1)?;
            rows.insert(row.get(0)?, serde_json::from_str(&body)?);
        }
    }
    let loaded = rows.len();
    let steps = stmt.get_status(StatementStatus::VmStep);
    let fullscan = stmt.get_status(StatementStatus::FullscanStep);
    Ok((
        serde_json::json!({&window.relation: rows}),
        loaded,
        steps,
        fullscan,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Program, Store, batch_tests::TempDirectory, snapshot};
    use rusqlite::{StatementStatus, params};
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
            let sql = &windows
                .iter()
                .find(|w| w.relation == "topics")
                .unwrap()
                .select;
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
            let mut stmt = store.db.prepare(sql).unwrap();
            assert_eq!(
                stmt.query_map([""], |_| Ok(()))
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap()
                    .len(),
                50
            );
            assert_eq!(stmt.get_status(StatementStatus::FullscanStep), 0);
            assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
            costs.push(stmt.get_status(StatementStatus::VmStep));
        }
        assert!(costs.windows(2).all(|pair| pair[0] == pair[1]), "{costs:?}");
        eprintln!("Topics first 50, SQLite statement steps at 100/1000/10000: {costs:?}");
    }
}
