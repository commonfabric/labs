//! Visible external links over the authored, issuer-stamped Topic relation.

use rusqlite::{Connection, Transaction, params};
use serde_json::{Map, Value, json};

use super::{
    Program,
    topics_activity::{TOPICS_V6, TOPICS_V7},
};
use crate::{Failure, Result};

const LIMIT: usize = 50;

pub(super) fn supported(program: &Program) -> bool {
    matches!(program.digest.as_str(), TOPICS_V6 | TOPICS_V7)
}

pub(super) fn valid_input(args: &Map<String, Value>) -> bool {
    super::web_link_input::valid(
        args,
        "url",
        "label",
        "kind",
        ["", "web", "pr", "topic", "session"].into_iter(),
    )
}

pub(super) fn install(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_topic_web_link (
           topic_key TEXT NOT NULL, added_at INTEGER NOT NULL, link_key TEXT NOT NULL,
           body TEXT NOT NULL, PRIMARY KEY(topic_key,added_at DESC,link_key)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    topic: &str,
    key: &str,
    body: &Value,
    time: Option<i64>,
) -> Result<i64> {
    let invalid = || Failure::internal("Invalid Topics link patch");
    let added = body["addedAt"]
        .as_i64()
        .filter(|time| *time > 0)
        .ok_or_else(invalid)?;
    let removed = body["removedAt"]
        .as_i64()
        .filter(|time| *time >= 0)
        .ok_or_else(invalid)?;
    let stamp = if removed == 0 { added } else { removed };
    if time != Some(stamp) {
        return Err(invalid());
    }
    if removed == 0 {
        tx.execute(
            "INSERT INTO row_topic_web_link VALUES(?1,?2,?3,?4)",
            params![topic, added, key, body.to_string()],
        )?;
    } else if tx.execute(
        "DELETE FROM row_topic_web_link WHERE topic_key=?1 AND added_at=?2 AND link_key=?3",
        params![topic, added, key],
    )? != 1
    {
        return Err(invalid());
    }
    Ok(stamp)
}

pub(super) fn detail(connection: &Connection, topic: &str, can_add: bool) -> Result<Value> {
    let mut read = connection.prepare_cached(
        "SELECT link_key,body FROM row_topic_web_link WHERE topic_key=?1
         ORDER BY added_at DESC,link_key LIMIT ?2",
    )?;
    let mut rows = read.query(params![topic, (LIMIT + 1) as i64])?;
    let mut links = Vec::new();
    while let Some(row) = rows.next()? {
        if links.len() == LIMIT {
            return Ok(json!({"canAdd":can_add,"more":true,"links":links}));
        }
        let mut body: Value =
            serde_json::from_str(row.get_ref(1)?.as_str().map_err(Failure::internal)?)?;
        body["id"] = json!(row.get::<_, String>(0)?);
        links.push(body);
    }
    Ok(json!({"canAdd":can_add,"more":false,"links":links}))
}
