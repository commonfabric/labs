//! Maintains and queries the derived nearest index in the ordinary row transaction.

use std::collections::BTreeSet;

use commonfabric_core_engine::Nearest;
use commonfabric_core_oplib::{Fuel, vector::Vector};
use commonfabric_core_store::vectors::{self, Entry, Neighbor, Window};
use rusqlite::{OptionalExtension, Transaction};
use serde_json::{Value, json};

use super::{Program, row_storage};
use crate::{Failure, Result};

const CLASS: u32 = 0;
const SCAN_FUEL: u64 = 8_000_000;

fn index(name: &str, program: &Program, scope: &str, issuer: &str) -> String {
    // Delimited canonical encoding keeps the plan and actor namespaces separate.
    json!(["nearest", name, program.digest, scope, issuer]).to_string()
}

fn issuer<'a>(nearest: &Nearest, row: &'a serde_json::Map<String, Value>) -> Result<&'a str> {
    if nearest.issuer_only {
        return row
            .get("issuer")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::new(500, "Invalid issuer in nearest source"));
    }
    Ok("")
}

pub(super) fn install(tx: &Transaction<'_>) -> Result<()> {
    vectors::install(tx)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_nearest_visibility (
           index_id TEXT PRIMARY KEY, revision INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )?;
    Ok(())
}

fn mark(tx: &Transaction<'_>, index: &str) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO row_nearest_visibility VALUES (?1,1)
         ON CONFLICT(index_id) DO UPDATE SET revision=revision+1",
    )?
    .execute([index])?;
    Ok(())
}

/// Replies for issuer views advance only when their own input partition changes.
pub(super) fn visible_revision(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    program: &Program,
    viewer: &str,
    revision: i64,
) -> Result<i64> {
    if program
        .compiled
        .direct_nearest()
        .is_none_or(|(_, search)| !search.issuer_only)
    {
        return Ok(revision);
    }
    Ok(tx
        .prepare_cached("SELECT revision FROM row_nearest_visibility WHERE index_id=?1")?
        .query_row([index(name, program, scope, viewer)], |row| row.get(0))
        .optional()?
        .unwrap_or(0))
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    program: &Program,
    patches: &Value,
) -> Result<()> {
    let Some((_, nearest)) = program.compiled.direct_nearest() else {
        return Ok(());
    };
    let malformed = || Failure::new(500, "Invalid nearest source patch");
    for patch in patches.as_array().ok_or_else(malformed)? {
        if patch["table"] != nearest.relation {
            continue;
        }
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        if let Some(row) = patch["row"].as_object() {
            let index = index(name, program, scope, issuer(nearest, row)?);
            let vector = nearest
                .vector(row, &mut Fuel::new(32))
                .map_err(|_| malformed())?;
            vectors::put(
                tx,
                Entry {
                    index: &index,
                    key,
                    class: CLASS,
                    position: 0,
                    vector: &vector,
                },
            )?;
            if nearest.issuer_only {
                mark(tx, &index)?;
            }
        } else if patch["row"].is_null() {
            let owner = if nearest.issuer_only {
                let row = row_storage::seek(tx, name, scope, &nearest.relation, key)?
                    .ok_or_else(malformed)?;
                issuer(nearest, &row)?.to_owned()
            } else {
                String::new()
            };
            let index = index(name, program, scope, &owner);
            vectors::remove(tx, &index, key)?;
            if nearest.issuer_only {
                mark(tx, &index)?;
            }
        } else {
            return Err(malformed());
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Cache(Option<(String, Window)>);

impl Cache {
    fn query(
        &mut self,
        tx: &Transaction<'_>,
        index: String,
        nearest: &Nearest,
    ) -> Result<&[Neighbor]> {
        if self.0.as_ref().is_none_or(|(active, _)| *active != index) {
            let vector = nearest
                .target
                .components()
                .iter()
                .map(|value| f64::from(*value))
                .collect::<Vec<_>>();
            let target = Vector::new("numbers", &vector, &mut Fuel::new(32))
                .map_err(|_| Failure::new(500, "Invalid verified target vector"))?;
            self.0 = Some((
                index.clone(),
                Window::new(
                    index,
                    BTreeSet::from([CLASS]),
                    target,
                    nearest.metric,
                    nearest.limit,
                ),
            ));
        }
        let (_, window) = self.0.as_mut().unwrap();
        window.update_in(tx, &mut Fuel::new(SCAN_FUEL))?;
        Ok(window.rows())
    }
}

pub(super) fn read(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    program: &Program,
    viewer: &str,
    cache: &mut Cache,
) -> Result<Value> {
    let (output, nearest) = program.compiled.direct_nearest().unwrap();
    let index = index(
        name,
        program,
        scope,
        if nearest.issuer_only { viewer } else { "" },
    );
    let mut hits = Vec::new();
    for neighbor in cache.query(tx, index, nearest)? {
        let row = row_storage::seek(tx, name, scope, &nearest.relation, &neighbor.key)?
            .ok_or_else(|| Failure::new(500, "Missing nearest source row"))?;
        if nearest.issuer_only && issuer(nearest, &row)? != viewer {
            return Err(Failure::new(500, "Nearest source scope mismatch"));
        }
        hits.push(Nearest::hit(&neighbor.key, &row, neighbor.distance));
    }
    Ok(json!({output:hits}))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, collections::BTreeMap, time::Instant};

    use serde_json::Map;

    use super::*;
    use crate::{
        session_role::{Role, Session},
        store::{Store, batch_tests::TempDirectory, open_space},
    };

    const WORKLOAD: &str = "nearest-probe";

    thread_local! {
        static INDEX_SCANS: Cell<usize> = const { Cell::new(0) };
        static SNAPSHOT_LOADS: Cell<usize> = const { Cell::new(0) };
    }

    fn trace(sql: &str) {
        if sql.starts_with("SELECT key,position,source,components FROM row_search_vectors") {
            INDEX_SCANS.set(INDEX_SCANS.get() + 1);
        }
        if sql
            .trim_start()
            .starts_with("SELECT relation,row_key,body FROM rows")
        {
            SNAPSHOT_LOADS.set(SNAPSHOT_LOADS.get() + 1);
        }
    }

    fn open(path: &std::path::Path) -> Store {
        let program = Program::load(json!({
            "tables":{"points":{"write":"issuer","read":"issuer","fields":{"issuer":"string","n":"integer"}}},
            "initial":{},"events":{},
            "view":{"hits":{"$":"nearest","table":"points","columns":["n"],"target":[0],"metric":"euclidean","limit":2}}
        }), false, false).unwrap();
        Store::open(path, BTreeMap::from([(WORKLOAD.into(), program)])).unwrap()
    }

    fn seed(store: &mut Store, count: u64, commit: bool) {
        let program = &store.programs[WORKLOAD];
        let tx = store.db.transaction().unwrap();
        open_space(&tx, WORKLOAD, "", program).unwrap();
        for index in 0..count {
            let key = json!(["alice", index.to_string()]).to_string();
            let row = json!({"issuer":"alice", "n":index + 2});
            apply(
                &tx,
                WORKLOAD,
                "",
                program,
                &json!([{"table":"points","key":key,"row":row}]),
            )
            .unwrap();
            row_storage::write(&tx, WORKLOAD, "", "points", &key, row.as_object()).unwrap();

            // An equally large separate issuer partition includes a winning vector.
            let key = json!(["bob", index.to_string()]).to_string();
            let row = json!({"issuer":"bob","n":index});
            apply(
                &tx,
                WORKLOAD,
                "",
                program,
                &json!([{"table":"points","key":key,"row":row}]),
            )
            .unwrap();
            row_storage::write(&tx, WORKLOAD, "", "points", &key, row.as_object()).unwrap();
        }
        if commit {
            tx.commit().unwrap();
        } else {
            tx.rollback().unwrap();
        }
    }

    #[test]
    fn index_rolls_back_with_rows_and_reopens_from_persisted_changes() {
        let temp = TempDirectory::new();
        let path = temp.0.join("nearest.sqlite");
        let mut store = open(&path);
        seed(&mut store, 2, false);
        let viewer = Session {
            id: "alice".into(),
            role: Role::Reader,
        };
        let first = store.read_as(WORKLOAD, &viewer, None).unwrap();
        assert!(first.reply["view"]["hits"].as_array().unwrap().is_empty());
        seed(&mut store, 3, true);
        let updated = store.read_as(WORKLOAD, &viewer, None).unwrap();
        assert_eq!(updated.reply["view"]["hits"][0]["row"]["n"], 2);
        drop(store);
        let mut store = open(&path);
        assert_eq!(
            store.read_as(WORKLOAD, &viewer, None).unwrap().reply,
            updated.reply
        );
    }

    #[test]
    #[ignore = "local 10k/100k durable nearest experiment"]
    fn measure_nearest_store_path() {
        let viewer = Session {
            id: "alice".into(),
            role: Role::Reader,
        };
        for count in [10_000, 100_000] {
            let temp = TempDirectory::new();
            let path = temp.0.join("nearest.sqlite");
            let mut store = open(&path);
            seed(&mut store, count, true);
            drop(store);
            let mut store = open(&path);
            store.db.trace(Some(trace));
            INDEX_SCANS.set(0);
            SNAPSHOT_LOADS.set(0);
            let start = Instant::now();
            let initial = store.read_as(WORKLOAD, &viewer, None).unwrap().reply["view"].clone();
            let cold = start.elapsed();
            assert_eq!(INDEX_SCANS.get(), 1);
            let start = Instant::now();
            for _ in 0..20 {
                assert_eq!(
                    store.read_as(WORKLOAD, &viewer, None).unwrap().reply["view"],
                    initial
                );
            }
            let warm = start.elapsed() / 20;
            assert_eq!(INDEX_SCANS.get(), 1);
            assert_eq!(SNAPSHOT_LOADS.get(), 0);

            let points: Map<String, Value> = (0..count)
                .map(|n| {
                    (
                        json!(["alice", n.to_string()]).to_string(),
                        json!({"issuer":"alice","n":n+2}),
                    )
                })
                .collect();
            let reference = store.programs[WORKLOAD].compiled.evaluate(json!({
                "op":"read","snapshot":{"points":points},"actor":{"id":"alice","role":"reader"}
            }));
            assert_eq!(reference["view"], initial);
            println!(
                "nearest visible={count} hidden={count} cold={cold:?} warm={warm:?} index_ranges=1+0 snapshot_loads=0"
            );
        }
    }
}
