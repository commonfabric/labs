//! Derived same-board prose references over the admitted public Topics relation.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use crate::{Failure, Result};

use super::prose_spans::{LINK_LIMIT, MAX_NUMBER, excerpt, mentions, render};
const INCOMING: &str = "SELECT m.source_number,r.row_key,json_extract(r.body,'$.number'),substr(json_extract(r.body,'$.title'),1,161)
          FROM row_topic_mentions AS m INDEXED BY row_topic_mentions_target CROSS JOIN rows AS r
            ON r.workload='topics' AND r.scope='' AND r.relation='topics'
            AND r.row_key=m.source_key
         WHERE m.target_number=?1
           AND NOT EXISTS(SELECT 1 FROM row_item_archive WHERE workload='topics' AND row_key=m.source_key)
         ORDER BY m.source_number,m.source_key LIMIT ?2";

pub(super) fn install(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_topic_mentions(
            source_key TEXT NOT NULL, source_number INTEGER NOT NULL, target_number INTEGER NOT NULL,
            PRIMARY KEY(source_key,target_number)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_topic_mentions_target
           ON row_topic_mentions(target_number,source_number,source_key);
         CREATE TABLE IF NOT EXISTS row_topic_mentions_version(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), version INTEGER NOT NULL
         ) STRICT;",
    )?;
    let version = tx
        .query_row(
            "SELECT version FROM row_topic_mentions_version WHERE singleton=1",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    match version {
        Some(1) => return Ok(()),
        Some(_) => {
            return Err(Failure::new(
                500,
                "Unsupported Topics mention index version",
            ));
        }
        None => {}
    }
    let mut query = tx.prepare(
        "SELECT row_key,body FROM rows
         WHERE workload='topics' AND scope='' AND relation='topics'
           AND NOT EXISTS(SELECT 1 FROM row_item_archive WHERE workload='topics' AND row_key=rows.row_key)",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let body: String = row.get(1)?;
        replace(tx, &key, &serde_json::from_str(&body)?)?;
    }
    tx.execute("INSERT INTO row_topic_mentions_version VALUES(1,1)", [])?;
    Ok(())
}

pub(super) fn remove(tx: &Transaction<'_>, source: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM row_topic_mentions WHERE source_key=?",
        [source],
    )?;
    Ok(())
}

pub(super) fn replace(tx: &Transaction<'_>, source: &str, row: &Value) -> Result<()> {
    remove(tx, source)?;
    let number = row["number"].as_i64().ok_or_else(corrupt)?;
    let body = row["body"].as_str().ok_or_else(corrupt)?;
    let mut insert = tx.prepare_cached("INSERT OR IGNORE INTO row_topic_mentions VALUES(?,?,?)")?;
    for mention in mentions(body) {
        if mention.number != number {
            insert.execute(params![source, number, mention.number])?;
        }
    }
    Ok(())
}

fn corrupt() -> Failure {
    Failure::new(500, "Invalid public Topics mention data")
}

fn stored_number(entry: &Value) -> Option<i64> {
    let number = entry["number"]
        .as_i64()
        .filter(|num| (1..=MAX_NUMBER).contains(num))?;
    (entry["key"] == format!("[{number}]")).then_some(number)
}

fn link(row: &rusqlite::Row<'_>) -> Result<(i64, Value)> {
    let number: i64 = row.get(0)?;
    let key: String = row.get(1)?;
    let stored: i64 = row.get(2)?;
    if stored != number || key != format!("[{number}]") {
        return Err(corrupt());
    }
    let title: String = row.get(3)?;
    Ok((
        number,
        json!({"number":number,"key":key,"title":excerpt(&title)}),
    ))
}

fn archived_links(db: &Connection, archived: &Value, field: &str) -> Result<BTreeMap<i64, Value>> {
    let Some(entries) = archived[field].as_array() else {
        return Ok(BTreeMap::new());
    };
    // The importer captures these arrays in canonical topic-number order.
    let by_number = entries
        .iter()
        .take(LINK_LIMIT + 1)
        .filter_map(stored_number)
        .collect::<Vec<_>>();
    let mut query = db.prepare_cached(
        "SELECT ids.value,row_key,json_extract(body,'$.number'),substr(json_extract(body,'$.title'),1,161)
           FROM json_each(?1) AS ids JOIN rows AS r
           ON r.workload='topics' AND r.scope='' AND r.relation='topics'
           AND r.row_key=printf('[%d]',ids.value)",
    )?;
    let mut rows = query.query([serde_json::to_string(&by_number)?])?;
    let mut links = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let (number, value) = link(row)?;
        links.insert(number, value);
    }
    Ok(links)
}

pub(super) fn detail(db: &Connection, topic: &mut Value) -> Result<()> {
    let number = topic["number"].as_i64().ok_or_else(corrupt)?;
    let key = topic["key"].as_str().ok_or_else(corrupt)?;
    let archived = &topic["archive"];
    let mut outgoing = archived_links(db, archived, "mentions")?;
    let mut incoming = archived_links(db, archived, "backlinks")?;
    let mut targets = db.prepare_cached(
        "SELECT m.target_number,r.row_key,json_extract(r.body,'$.number'),substr(json_extract(r.body,'$.title'),1,161)
           FROM row_topic_mentions AS m JOIN rows AS r
             ON r.workload='topics' AND r.scope='' AND r.relation='topics'
             AND r.row_key=printf('[%d]',m.target_number)
          WHERE m.source_key=?1
            AND NOT EXISTS(SELECT 1 FROM row_item_archive WHERE workload='topics' AND row_key=m.source_key)
          ORDER BY m.target_number LIMIT ?2"
    )?;
    let mut rows = targets.query(params![key, LINK_LIMIT + 1])?;
    while let Some(row) = rows.next()? {
        let (number, value) = link(row)?;
        outgoing.insert(number, value);
    }
    let mut sources = db.prepare_cached(INCOMING)?;
    let mut rows = sources.query(params![number, LINK_LIMIT + 1])?;
    while let Some(row) = rows.next()? {
        let (number, value) = link(row)?;
        incoming.insert(number, value);
    }

    render(topic, Some("archive"), "body", outgoing, incoming)
}

#[cfg(test)]
mod tests {
    use super::{INCOMING, LINK_LIMIT, install, mentions};
    use rusqlite::{Connection, StatementStatus, params};

    #[test]
    fn reverse_lookup_stops_after_the_first_window_even_for_a_crowded_target() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE rows(workload TEXT,scope TEXT,relation TEXT,row_key TEXT,body TEXT,
                                PRIMARY KEY(workload,scope,relation,row_key));
             CREATE TABLE row_item_archive(workload TEXT NOT NULL,row_key TEXT NOT NULL,PRIMARY KEY(workload,row_key));",
        )
        .unwrap();
        let tx = db.transaction().unwrap();
        install(&tx).unwrap();
        tx.commit().unwrap();
        let mut costs = Vec::new();
        for cutoff in [100, 10_000] {
            let tx = db.transaction().unwrap();
            tx.execute(
                "WITH RECURSIVE n(value) AS (VALUES(2) UNION ALL SELECT value+1 FROM n WHERE value<?1)
                 INSERT OR IGNORE INTO rows
                 SELECT 'topics','','topics',printf('[%d]',value),
                        json_object('number',value,'title',printf('Topic %d',value),'body','text')
                   FROM n",
                [cutoff],
            ).unwrap();
            tx.execute(
                "INSERT OR IGNORE INTO row_topic_mentions
                 SELECT row_key,json_extract(body,'$.number'),1 FROM rows",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
            let mut query = db.prepare(INCOMING).unwrap();
            let numbers = query
                .query_map(params![1, LINK_LIMIT + 1], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(numbers, (2..=52).collect::<Vec<_>>());
            costs.push(query.get_status(StatementStatus::VmStep));
        }
        println!("SQLite VM steps for 51 indexed hits at 99 and 9,999 candidates: {costs:?}");
        assert!(costs.iter().all(|steps| (1..2_000).contains(steps)));
    }

    #[test]
    fn mentions_keep_unicode_labels_and_require_canonical_board_numbers() {
        let body = "📝 [naïve 🏷][#42], #9, [x][key123], [zero][#0], [padded][#05], \
                    [large][#9007199254740992], [ ][#6], \\[escaped][#7], [line\nbreak][#8], \
                    [again][#42]";
        let found = mentions(body);
        assert_eq!(
            found
                .iter()
                .map(|item| (item.label, item.number, &body[item.span.clone()]))
                .collect::<Vec<_>>(),
            [
                ("naïve 🏷", 42, "[naïve 🏷][#42]"),
                ("again", 42, "[again][#42]")
            ]
        );
    }
}
