//! Indexed positions for ordinary ordered append collections.

use commonfabric_core_engine::APPEND_ORDER;
use rusqlite::{Connection, params};

use crate::Result;

use super::{locked_primitive, locked_text, mixed_rows};

const JSON_ORDER: &str = "json_extract(body,'$.__cf_append_order')";
const JSON_INTEGER: &str = "json_valid(body) AND json_type(body,'$.__cf_append_order')='integer'";

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS crr_ordered_append_position ON rows
         (workload,scope,relation,{JSON_ORDER},row_key) WHERE {JSON_INTEGER}"
    ))?;
    let layouts = db
        .prepare("SELECT workload,descriptor FROM crr_primitive_layout")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (workload, descriptor) in layouts {
        install_primitive_index(db, &workload, &locked_primitive::decode(&descriptor)?)?;
    }
    Ok(())
}

pub(super) fn install_primitive_index(
    db: &Connection,
    workload: &str,
    layout: &locked_primitive::Layout,
) -> Result<()> {
    if let Some(column) = layout.order_column(APPEND_ORDER) {
        let table = layout.table(workload);
        db.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS {table}_position ON {table}(scope,{column},row_key)"
        ))?;
    }
    Ok(())
}

pub(super) fn latest(
    db: &Connection,
    workload: &str,
    scope: &str,
    relation: &str,
    limit: usize,
) -> Result<Option<Vec<(String, i64)>>> {
    let mut rows = Vec::new();
    if let Some(layout) = locked_primitive::lookup(db, workload, relation)? {
        let Some(column) = layout.order_column(APPEND_ORDER) else {
            return Ok(None);
        };
        let table = layout.table(workload);
        let mut statement = db.prepare_cached(&format!(
            "SELECT row_key,{column} FROM {table}
             WHERE scope=? ORDER BY {column} DESC,row_key DESC LIMIT ?"
        ))?;
        for row in
            statement.query_map(params![scope, limit], |row| Ok((row.get(0)?, row.get(1)?)))?
        {
            rows.push(row?);
        }
    } else {
        if mixed_rows::lookup(db, workload, relation)?.is_some()
            || locked_text::lookup(db, workload, relation)?.is_some()
        {
            return Ok(None);
        }
        let mut statement = db.prepare_cached(&format!(
            "SELECT row_key,{JSON_ORDER} FROM rows
             WHERE workload=? AND scope=? AND relation=? AND {JSON_INTEGER}
             ORDER BY {JSON_ORDER} DESC,row_key DESC LIMIT ?"
        ))?;
        for row in statement.query_map(params![workload, scope, relation, limit], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })? {
            rows.push(row?);
        }
    }
    Ok(Some(rows))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use serde_json::json;

    use super::*;
    use crate::store::row_storage;

    fn measured<T>(db: &Connection, call: impl FnOnce() -> T) -> (T, usize) {
        let steps = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&steps);
        db.progress_handler(
            1,
            Some(move || {
                observed.fetch_add(1, Ordering::Relaxed);
                false
            }),
        );
        let value = call();
        db.progress_handler(0, None::<fn() -> bool>);
        (value, steps.load(Ordering::Relaxed))
    }

    #[test]
    fn newest_positions_are_bounded_for_json_and_typed_rows() {
        for typed in [false, true] {
            let mut costs = Vec::new();
            for size in [0, 100, 10_000] {
                let mut db = Connection::open_in_memory().unwrap();
                db.execute_batch(
                    "CREATE TABLE spaces(
                        workload TEXT, scope TEXT, PRIMARY KEY(workload,scope)
                     ) WITHOUT ROWID;
                     CREATE TABLE rows(
                        workload TEXT, scope TEXT, relation TEXT, row_key TEXT, body TEXT,
                        PRIMARY KEY(workload,scope,relation,row_key)
                     ) WITHOUT ROWID;
                     INSERT INTO spaces VALUES('messages','a'),('messages','b');",
                )
                .unwrap();
                row_storage::install(&db).unwrap();
                let tx = db.transaction().unwrap();
                if typed {
                    use locked_primitive::{Field, Kind, Layout};
                    let layout = Layout {
                        relation_id: "0".repeat(64),
                        fields: vec![Field {
                            id: "1".repeat(64),
                            storage: APPEND_ORDER.into(),
                            kind: Kind::Integer,
                        }],
                    };
                    layout
                        .create_table(&tx, "messages", &layout.table("messages"))
                        .unwrap();
                    tx.execute(
                        "INSERT INTO crr_primitive_layout VALUES('messages','items',?)",
                        [serde_json::to_string(&layout).unwrap()],
                    )
                    .unwrap();
                }
                for position in 1..=size {
                    let row = json!({APPEND_ORDER: position});
                    let row = row.as_object();
                    row_storage::write(&tx, "messages", "a", "items", &position.to_string(), row)
                        .unwrap();
                }
                let other = json!({APPEND_ORDER: 20_000});
                row_storage::write(&tx, "messages", "b", "items", "other", other.as_object())
                    .unwrap();
                tx.commit().unwrap();
                // Reopen of a populated typed layout created before this index existed.
                row_storage::install(&db).unwrap();

                let ((candidate, base), steps) = measured(&db, || {
                    let candidate = latest(&db, "messages", "a", "items", 1).unwrap().unwrap();
                    (
                        candidate,
                        latest(&db, "messages", "a", "items", 2).unwrap().unwrap(),
                    )
                });
                let (before, scanned) = measured(&db, || {
                    let mut maximum = 0;
                    row_storage::visit(&db, "messages", "a", Some("items"), |_, _, stored| {
                        maximum = maximum.max(stored.decode()?[APPEND_ORDER].as_i64().unwrap());
                        Ok(true)
                    })
                    .unwrap();
                    maximum
                });
                assert_eq!(candidate.first().map_or(0, |row| row.1), before);
                assert_eq!(before, size);
                assert_eq!(base.get(1).map(|row| row.1), (size > 1).then_some(size - 1));

                let tx = db.transaction().unwrap();
                row_storage::write(
                    &tx,
                    "messages",
                    "a",
                    "items",
                    "rolled-back",
                    json!({APPEND_ORDER: size + 1}).as_object(),
                )
                .unwrap();
                assert_eq!(
                    latest(&tx, "messages", "a", "items", 1).unwrap().unwrap()[0].1,
                    size + 1
                );
                tx.rollback().unwrap();
                assert_eq!(
                    latest(&db, "messages", "a", "items", 1).unwrap().unwrap(),
                    candidate
                );
                costs.push((scanned, steps));
            }
            println!("typed={typed}: SQLite VM steps for 0/100/10,000 rows: {costs:?}");
            assert_eq!(costs[1].1, costs[2].1);
            assert!(costs[2].0 > 100 * costs[2].1);
        }
    }
}
