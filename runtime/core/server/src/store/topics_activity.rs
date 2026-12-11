//! Derived topic activity and comment indexes for the verified public plan.

use crate::{Failure, Result};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::Program;

pub(super) const PLAN_DIGEST: &str =
    "5ba1d7210a106ec01e7e579b77407743a4d76649e1910d788f4467b73a7bf645";

pub(super) fn supported(program: &Program) -> bool {
    program.digest == PLAN_DIGEST && super::topics_search::supported(program)
}

pub(super) fn install(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_topic_activity_init(singleton INTEGER PRIMARY KEY CHECK(singleton=1));
         CREATE TABLE IF NOT EXISTS row_topic_activity(
           row_key TEXT PRIMARY KEY, number INTEGER NOT NULL,
           filed_at INTEGER NOT NULL DEFAULT 0, comment_at INTEGER NOT NULL DEFAULT 0,
           archive_at INTEGER NOT NULL DEFAULT 0, comment_count INTEGER NOT NULL DEFAULT 0,
           activity INTEGER GENERATED ALWAYS AS(max(filed_at,comment_at,archive_at)) STORED
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_topic_activity_order ON row_topic_activity(activity DESC,number DESC);
         CREATE TABLE IF NOT EXISTS row_topic_comment_order(
           topic_key TEXT NOT NULL, posted_at INTEGER NOT NULL, comment_key TEXT NOT NULL,
           PRIMARY KEY(topic_key,posted_at,comment_key)
         ) STRICT, WITHOUT ROWID;
         CREATE TRIGGER IF NOT EXISTS row_topic_archive_insert AFTER INSERT ON public_topic_archive
         BEGIN
           UPDATE row_topic_activity SET archive_at=CASE json_type(NEW.summary,'$.lastActivityAt')
             WHEN 'integer' THEN json_extract(NEW.summary,'$.lastActivityAt')
             WHEN 'text' THEN coalesce(CAST(round(unixepoch(json_extract(NEW.summary,'$.lastActivityAt'),'subsec')*1000) AS INTEGER),0)
             ELSE 0 END WHERE row_key=NEW.row_key;
         END;
         CREATE TRIGGER IF NOT EXISTS row_topic_archive_update AFTER UPDATE OF summary ON public_topic_archive
         BEGIN
           UPDATE row_topic_activity SET archive_at=CASE json_type(NEW.summary,'$.lastActivityAt')
             WHEN 'integer' THEN json_extract(NEW.summary,'$.lastActivityAt')
             WHEN 'text' THEN coalesce(CAST(round(unixepoch(json_extract(NEW.summary,'$.lastActivityAt'),'subsec')*1000) AS INTEGER),0)
             ELSE 0 END WHERE row_key=NEW.row_key;
         END;",
    )?;
    if tx
        .query_row("SELECT 1 FROM row_topic_activity_init", [], |_| Ok(()))
        .optional()?
        .is_some()
    {
        return Ok(());
    }
    tx.execute_batch(
        "INSERT INTO row_topic_activity(row_key,number,archive_at)
           SELECT r.row_key,json_extract(r.body,'$.number'),
             CASE json_type(a.summary,'$.lastActivityAt')
               WHEN 'integer' THEN json_extract(a.summary,'$.lastActivityAt')
               WHEN 'text' THEN coalesce(CAST(round(unixepoch(json_extract(a.summary,'$.lastActivityAt'),'subsec')*1000) AS INTEGER),0)
               ELSE 0 END
           FROM rows AS r LEFT JOIN public_topic_archive AS a ON a.row_key=r.row_key
           WHERE r.workload='topics' AND r.scope='' AND r.relation='topics';
         INSERT INTO row_topic_comment_order
           SELECT json_extract(body,'$.topicId'),json_extract(body,'$.postedAt'),row_key
           FROM rows WHERE workload='topics' AND scope='' AND relation='comments';
         UPDATE row_topic_activity SET
           comment_at=coalesce((SELECT max(posted_at) FROM row_topic_comment_order
             WHERE topic_key=row_topic_activity.row_key),0),
           comment_count=(SELECT count(*) FROM row_topic_comment_order WHERE topic_key=row_topic_activity.row_key);
         INSERT INTO row_topic_activity_init VALUES (1);",
    )?;
    Ok(())
}

pub(super) fn apply(tx: &Transaction<'_>, patches: &Value, time: Option<i64>) -> Result<()> {
    let malformed = || Failure::new(500, "Invalid Topics activity patch");
    for patch in patches.as_array().ok_or_else(malformed)? {
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        let body = &patch["row"];
        match patch["table"].as_str() {
            Some("topics") => {
                let number = body["number"].as_i64().ok_or_else(malformed)?;
                let filed_at = time.ok_or_else(malformed)?;
                tx.execute(
                    "INSERT INTO row_topic_activity(row_key,number,filed_at) VALUES (?1,?2,?3)",
                    params![key, number, filed_at],
                )?;
            }
            Some("comments") => {
                let topic = body["topicId"].as_str().ok_or_else(malformed)?;
                let posted = body["postedAt"].as_i64().ok_or_else(malformed)?;
                if time != Some(posted) {
                    return Err(malformed());
                }
                tx.execute(
                    "INSERT INTO row_topic_comment_order VALUES (?1,?2,?3)",
                    params![topic, posted, key],
                )?;
                if tx.execute(
                    "UPDATE row_topic_activity SET comment_count=comment_count+1,
                        comment_at=max(comment_at,?2) WHERE row_key=?1",
                    params![topic, posted],
                )? != 1
                {
                    return Err(malformed());
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn activity(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Value> {
    let opened: i64 = row.get(offset)?;
    let latest: i64 = row.get(offset + 1)?;
    let count: i64 = row.get(offset + 2)?;
    let mut metadata = json!({"commentCount":count});
    if opened > 0 {
        metadata["createdAt"] = json!(opened);
    }
    if latest > 0 {
        metadata["lastActivityAt"] = json!(latest);
    }
    Ok(metadata)
}

pub(super) fn summary(connection: &Connection, key: &str) -> Result<Option<Value>> {
    Ok(connection
        .prepare_cached(
            "SELECT filed_at,activity,comment_count FROM row_topic_activity WHERE row_key=?1",
        )?
        .query_row([key], |row| activity(row, 0))
        .optional()?)
}

pub(super) fn board(connection: &Connection) -> Result<Vec<Value>> {
    let mut select = connection.prepare_cached(
        "SELECT a.row_key,a.filed_at,a.activity,a.comment_count,r.body
         FROM row_topic_activity AS a INDEXED BY row_topic_activity_order
         JOIN rows AS r ON r.workload='topics' AND r.scope='' AND r.relation='topics' AND r.row_key=a.row_key
         ORDER BY a.activity DESC,a.number DESC LIMIT 50",
    )?;
    let mut rows = select.query([])?;
    let mut topics = Vec::new();
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let encoded: String = row.get(4)?;
        let data: Value = serde_json::from_str(&encoded)?;
        topics.push(json!({
            "$key": key, "number": data["number"], "title": data["title"], "body": data["body"],
            "activity": activity(row, 1)?,
        }));
    }
    Ok(topics)
}

pub(super) fn discussion(connection: &Connection, key: &str) -> Result<Value> {
    let mut metadata =
        summary(connection, key)?.ok_or_else(|| Failure::new(404, "Unknown topic"))?;
    let mut select = connection.prepare_cached(
        "SELECT c.comment_key,r.body FROM row_topic_comment_order AS c
         JOIN rows AS r ON r.workload='topics' AND r.scope='' AND r.relation='comments' AND r.row_key=c.comment_key
         WHERE c.topic_key=?1 ORDER BY c.posted_at,c.comment_key",
    )?;
    let mut rows = select.query([key])?;
    let mut comments = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let encoded: String = row.get(1)?;
        let data: Value = serde_json::from_str(&encoded)?;
        comments.push(json!({
            "id":id,"body":data["body"],"issuer":data["issuer"],"createdAt":data["postedAt"],
        }));
    }
    metadata["comments"] = json!(comments);
    Ok(metadata)
}
