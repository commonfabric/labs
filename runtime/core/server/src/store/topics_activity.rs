//! Derived topic activity and comment indexes for the verified public plan.

use crate::{Failure, Result};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{
    Program,
    window_pager::{self, IndexedWindow, WindowViewer},
};

pub(super) const TOPICS_V2: &str =
    "7be529e239ba4a5e804b6204873068131003b32e4d339580df60cfb4680128db";
pub(super) const TOPICS_V3: &str =
    "5ba1d7210a106ec01e7e579b77407743a4d76649e1910d788f4467b73a7bf645";

pub(super) const TOPICS_V4: &str =
    "b5a69960341bd6a030ca68b8fac2b6473b4d15fdb5c86e3b7d3fed89a348200b";

pub(super) const TOPICS_V5: &str =
    "548ef7909e8fdb210764aef7bb62d229cd9f119e07d21853173cee1ae08e5136";

pub(super) const TOPICS_V6: &str =
    "257d3cb7a93939416db55bb3af628a28009bf08cf9c6776050e963206ea45725";

pub(super) const TOPICS_V7: &str =
    "92dc53cb486fa600859c36f455812e3bd61b1ed7f8b73c8f8c7b141c474aad98";

pub(super) fn is_edit(program: &Program, event: &str) -> bool {
    matches!(program.digest.as_str(), TOPICS_V5 | TOPICS_V6 | TOPICS_V7)
        && matches!(event, "renameTopic" | "editTopicBody")
}

pub(super) fn supported(program: &Program) -> bool {
    matches!(
        program.digest.as_str(),
        TOPICS_V3 | TOPICS_V4 | TOPICS_V5 | TOPICS_V6
    ) && super::topics_search::supported(program)
}

fn archive_time(alias: &str) -> String {
    let millis = |key| {
        format!(
        "CASE json_type({alias}.summary,'$.{key}')
         WHEN 'integer' THEN json_extract({alias}.summary,'$.{key}')
         WHEN 'text' THEN CAST(round(unixepoch(json_extract({alias}.summary,'$.{key}'),'subsec')*1000) AS INTEGER)
         END"
    )
    };
    format!(
        "coalesce(nullif({},0),{},0)",
        millis("lastActivityAt"),
        millis("createdAt")
    )
}

pub(super) fn install_archive_triggers(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS row_item_archive_topic_insert AFTER INSERT ON row_item_archive
         WHEN NEW.workload='topics'
         BEGIN
           UPDATE row_topic_activity SET archive_at={archive_time} WHERE row_key=NEW.row_key;
         END;
         CREATE TRIGGER IF NOT EXISTS row_item_archive_topic_update AFTER UPDATE OF summary ON row_item_archive
         WHEN NEW.workload='topics'
         BEGIN
           UPDATE row_topic_activity SET archive_at={archive_time} WHERE row_key=NEW.row_key;
         END;",
        archive_time = archive_time("NEW"),
    ))?;
    Ok(())
}

pub(super) fn install(tx: &Transaction<'_>) -> Result<()> {
    window_pager::install(tx)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_topic_page (
           actor TEXT PRIMARY KEY, shown INTEGER NOT NULL CHECK(shown>50 AND shown%50=0)
         ) STRICT, WITHOUT ROWID;
         INSERT INTO row_window_page(workload,scope,window,actor,shown)
           SELECT 'topics','','board',actor,shown FROM row_topic_page WHERE true
           ON CONFLICT(workload,scope,window,actor) DO NOTHING;
         DELETE FROM row_topic_page;",
    )?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_topic_activity_init(singleton INTEGER PRIMARY KEY CHECK(singleton=1));
         CREATE TABLE IF NOT EXISTS row_topic_activity(
           row_key TEXT PRIMARY KEY, number INTEGER NOT NULL,
           filed_at INTEGER NOT NULL DEFAULT 0, local_activity_at INTEGER NOT NULL DEFAULT 0,
           archive_at INTEGER NOT NULL DEFAULT 0, comment_count INTEGER NOT NULL DEFAULT 0,
           activity INTEGER GENERATED ALWAYS AS(max(filed_at,local_activity_at,archive_at)) STORED
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_topic_activity_order ON row_topic_activity(activity DESC,number DESC);
         CREATE TABLE IF NOT EXISTS row_topic_comment_order(
           topic_key TEXT NOT NULL, posted_at INTEGER NOT NULL, comment_key TEXT NOT NULL,
           PRIMARY KEY(topic_key,posted_at,comment_key)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_topic_comment_changes(
           comment_key TEXT PRIMARY KEY, change_key TEXT NOT NULL, retracted INTEGER NOT NULL
         ) STRICT, WITHOUT ROWID;
         ",
    )?;
    let former_clock = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('row_topic_activity') WHERE name='comment_at')",
        [], |row| row.get::<_, bool>(0),
    )?;
    if former_clock {
        tx.execute_batch(
            "ALTER TABLE row_topic_activity RENAME COLUMN comment_at TO local_activity_at",
        )?;
    }
    let revision_column = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('row_topic_activity') WHERE name='comment_revision')",
        [], |row| row.get::<_, bool>(0),
    )?;
    if !revision_column {
        // Existing v3 stores retain filing history. Refresh only the archive
        // component of their ordering and replace both v3 archive triggers.
        tx.execute_batch(&format!(
            "ALTER TABLE row_topic_activity ADD COLUMN comment_revision INTEGER NOT NULL DEFAULT 0;
             DROP TRIGGER IF EXISTS row_topic_archive_insert;
             DROP TRIGGER IF EXISTS row_topic_archive_update;
             DROP TRIGGER IF EXISTS row_item_archive_topic_insert;
             DROP TRIGGER IF EXISTS row_item_archive_topic_update;
             UPDATE row_topic_activity SET archive_at={archive_time}
             FROM row_item_archive AS a WHERE a.workload='topics' AND row_topic_activity.row_key=a.row_key;",
            archive_time = archive_time("a"),
        ))?;
    }
    install_archive_triggers(tx)?;
    if tx
        .query_row("SELECT 1 FROM row_topic_activity_init", [], |_| Ok(()))
        .optional()?
        .is_some()
    {
        return Ok(());
    }
    tx.execute_batch(&format!(
        "INSERT INTO row_topic_activity(row_key,number,archive_at)
           SELECT r.row_key,json_extract(r.body,'$.number'),{archive_time}
           FROM rows AS r LEFT JOIN row_item_archive AS a ON a.workload='topics' AND a.row_key=r.row_key
           WHERE r.workload='topics' AND r.scope='' AND r.relation='topics';
         INSERT INTO row_topic_comment_order
           SELECT json_extract(body,'$.topicId'),json_extract(body,'$.postedAt'),row_key
           FROM rows WHERE workload='topics' AND scope='' AND relation='comments';
         INSERT INTO row_topic_comment_changes
           SELECT json_extract(body,'$.commentId'),row_key,json_extract(body,'$.retracted')
           FROM rows WHERE workload='topics' AND scope='' AND relation='commentChanges';
         WITH changed AS (
           SELECT json_extract(body,'$.topicId') AS topic_key,max(json_extract(body,'$.changedAt')) AS stamp
           FROM rows WHERE workload='topics' AND scope='' AND relation='commentChanges'
           GROUP BY topic_key
         ), comments AS (
           SELECT ordered.topic_key,max(ordered.posted_at) AS stamp,
             sum(coalesce(edits.retracted,0)=0) AS visible
           FROM row_topic_comment_order AS ordered
           LEFT JOIN row_topic_comment_changes AS edits ON ordered.comment_key=edits.comment_key
           GROUP BY ordered.topic_key
         )
         UPDATE row_topic_activity AS activity SET
           local_activity_at=max(comments.stamp,coalesce(changed.stamp,0)), comment_count=comments.visible
         FROM comments LEFT JOIN changed USING(topic_key) WHERE activity.row_key=comments.topic_key;
         INSERT INTO row_topic_activity_init VALUES (1);",
        archive_time = archive_time("a"),
    ))?;
    Ok(())
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    patches: &Value,
    time: Option<i64>,
    editing: bool,
) -> Result<()> {
    let malformed = || Failure::new(500, "Invalid Topics activity patch");
    for patch in patches.as_array().ok_or_else(malformed)? {
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        let body = &patch["row"];
        match patch["table"].as_str() {
            Some("topics") => {
                let number = body["number"].as_i64().ok_or_else(malformed)?;
                let stamp = time.ok_or_else(malformed)?;
                if editing {
                    if tx.execute(
                        "UPDATE row_topic_activity SET local_activity_at=max(local_activity_at,?3),
                         comment_revision=comment_revision+1 WHERE row_key=?1 AND number=?2",
                        params![key, number, stamp],
                    )? != 1
                    {
                        return Err(malformed());
                    }
                } else {
                    tx.execute(
                        "INSERT INTO row_topic_activity(row_key,number,filed_at) VALUES (?1,?2,?3)",
                        params![key, number, stamp],
                    )?;
                }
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
                    "UPDATE row_topic_activity SET comment_count=comment_count+1, comment_revision=comment_revision+1,
                        local_activity_at=max(local_activity_at,?2) WHERE row_key=?1",
                    params![topic, posted],
                )? != 1
                {
                    return Err(malformed());
                }
            }
            Some("commentChanges") => {
                let topic = body["topicId"].as_str().ok_or_else(malformed)?;
                let comment = body["commentId"].as_str().ok_or_else(malformed)?;
                let changed = body["changedAt"].as_i64().ok_or_else(malformed)?;
                let retracted = body["retracted"].as_bool().ok_or_else(malformed)?;
                if time != Some(changed) {
                    return Err(malformed());
                }
                if tx.execute(
                    "INSERT INTO row_topic_comment_changes(comment_key,change_key,retracted)
                     SELECT comment_key,?3,?4 FROM row_topic_comment_order
                     WHERE topic_key=?1 AND comment_key=?2
                     ON CONFLICT(comment_key) DO UPDATE SET retracted=excluded.retracted
                     WHERE change_key=excluded.change_key AND retracted=0",
                    params![topic, comment, key, retracted],
                )? != 1
                {
                    return Err(malformed());
                }
                if tx.execute(
                    "UPDATE row_topic_activity SET comment_count=comment_count-?3,
                      local_activity_at=max(local_activity_at,?2), comment_revision=comment_revision+1
                     WHERE row_key=?1",
                    params![topic, changed, retracted],
                )? != 1
                {
                    return Err(malformed());
                }
            }
            Some("topicLinks") => {
                let topic = body["topicId"].as_str().ok_or_else(malformed)?;
                let stamp = super::topics_links::apply(tx, topic, key, body, time)?;
                if tx.execute(
                    "UPDATE row_topic_activity SET local_activity_at=max(local_activity_at,?2)
                     WHERE row_key=?1",
                    params![topic, stamp],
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
    let revision: i64 = row.get(offset + 3)?;
    let mut metadata = json!({"commentCount":count,"commentRevision":revision});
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
            "SELECT filed_at,activity,comment_count,comment_revision FROM row_topic_activity WHERE row_key=?1",
        )?
        .query_row([key], |row| activity(row, 0))
        .optional()?)
}

const BOARD: IndexedWindow<'static> = IndexedWindow {
    name: "board",
    page_size: 50,
    by_workload: false,
    select: "SELECT a.row_key,a.filed_at,a.activity,a.comment_count,a.comment_revision,r.body
             FROM row_topic_activity AS a INDEXED BY row_topic_activity_order
             JOIN rows AS r ON r.workload='topics' AND r.scope=?1 AND r.relation='topics' AND r.row_key=a.row_key
             ORDER BY a.activity DESC,a.number DESC LIMIT ?2 OFFSET ?3",
};

fn viewer(actor: &str) -> WindowViewer<'_> {
    WindowViewer {
        workload: "topics",
        scope: "",
        actor,
    }
}

pub(super) fn set_card_limit(tx: &Transaction<'_>, actor: &str, shown: i64) -> Result<bool> {
    BOARD.set_limit(tx, &viewer(actor), shown)
}

pub(super) fn board(connection: &Connection, actor: &str) -> Result<(Vec<Value>, Value)> {
    BOARD.read(connection, &viewer(actor), |row| {
        let key: String = row.get(0)?;
        let encoded: String = row.get(5)?;
        let data: Value = serde_json::from_str(&encoded)?;
        Ok(json!({
            "$key": key, "number": data["number"], "title": data["title"], "body": data["body"],
            "activity": activity(row, 1)?,
        }))
    })
}

pub(super) fn comment_count(connection: &Connection, key: &str) -> Result<i64> {
    Ok(connection
        .prepare_cached("SELECT comment_count FROM row_topic_activity WHERE row_key=?1")?
        .query_row([key], |row| row.get(0))
        .optional()?
        .unwrap_or(0))
}

pub(super) fn discussion(
    connection: &Connection,
    program: &Program,
    key: &str,
    slice: Option<super::item_children::Slice>,
) -> Result<Value> {
    let mut metadata =
        summary(connection, key)?.ok_or_else(|| Failure::new(404, "Unknown topic"))?;
    let mut select = connection.prepare_cached(
        "SELECT c.comment_key,r.body,change.body FROM row_topic_comment_order AS c
         JOIN rows AS r ON r.workload='topics' AND r.scope='' AND r.relation='comments' AND r.row_key=c.comment_key
         LEFT JOIN row_topic_comment_changes AS edits ON edits.comment_key=c.comment_key
         LEFT JOIN rows AS change ON change.workload='topics' AND change.scope=''
           AND change.relation='commentChanges' AND change.row_key=edits.change_key
         WHERE c.topic_key=?1 AND coalesce(edits.retracted,0)=0
         ORDER BY c.posted_at,c.comment_key LIMIT ?2 OFFSET ?3",
    )?;
    let (limit, offset) = slice.map_or((-1, 0), |slice| (slice.limit, slice.offset));
    let mut rows = select.query(params![key, limit, offset])?;
    let mut comments = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let encoded: String = row.get(1)?;
        let data: Value = serde_json::from_str(&encoded)?;
        let mut projected = json!({
            "id":id,"body":data["body"],"issuer":data["issuer"],"createdAt":data["postedAt"],
        });
        if let Some(change) = row.get::<_, Option<String>>(2)? {
            let edit: Value = serde_json::from_str(&change)?;
            projected["body"] = edit["body"].clone();
            projected["editedAt"] = edit["editedAt"].clone();
        }
        comments.push(projected);
    }
    metadata["comments"] = json!(comments);
    metadata["canManageComments"] = json!(matches!(
        program.digest.as_str(),
        TOPICS_V4 | TOPICS_V5 | TOPICS_V6
    ));
    Ok(metadata)
}

// The legacy discussion tables retain the original filing clocks. Match
// those clocks and derived metadata in the shared read index in one transaction.
pub(super) fn bind_rank(tx: &Transaction<'_>) -> Result<()> {
    let metadata = |row: &str| {
        format!(
        "json_patch(json_object('commentCount',{row}.comment_count,'commentRevision',{row}.comment_revision),
          json_object('createdAt',CASE WHEN {row}.filed_at>0 THEN {row}.filed_at END,
                      'lastActivityAt',CASE WHEN {row}.activity>0 THEN {row}.activity END))"
    )
    };
    let write_rank = format!(
        "INSERT INTO row_activity_rank(workload,row_key,position,stamp,metadata)
           VALUES('topics',NEW.row_key,NEW.number,NEW.activity,{})
           ON CONFLICT(workload,row_key) DO UPDATE SET
             position=excluded.position,stamp=excluded.stamp,metadata=excluded.metadata;",
        metadata("NEW")
    );
    tx.execute_batch(&format!(
        "INSERT INTO row_activity_rank(workload,row_key,position,stamp,metadata)
           SELECT 'topics',a.row_key,a.number,a.activity,{metadata} FROM row_topic_activity AS a;
         CREATE TRIGGER row_topic_rank_insert AFTER INSERT ON row_topic_activity
         BEGIN {write_rank} END;
         CREATE TRIGGER row_topic_rank_update AFTER UPDATE ON row_topic_activity
         BEGIN {write_rank} END;
         CREATE TRIGGER row_topic_rank_delete AFTER DELETE ON row_topic_activity
         BEGIN DELETE FROM row_activity_rank WHERE workload='topics' AND row_key=OLD.row_key; END;",
        metadata = metadata("a"),
    ))?;
    Ok(())
}

// A stopped transition from the retained clock table to the authored relation.
pub(super) fn adopt_authored(
    tx: &Transaction<'_>,
    workload: &str,
    old: &Program,
    next: &Program,
) -> Result<()> {
    if (old.digest.as_str(), next.digest.as_str()) != (TOPICS_V6, TOPICS_V7) {
        return Ok(());
    }
    let refuse = || {
        Failure::new(
            409,
            "Stored Topics activity does not match its retained plan",
        )
    };
    if workload != "topics"
        || super::has_cfc_metadata(tx)?
        || tx.query_row(
            "SELECT count(*) FROM spaces WHERE workload=?1 AND scope=''",
            [workload],
            |row| row.get::<_, usize>(0),
        )? != 1
    {
        return Err(refuse());
    }
    let mut indexed = 0;
    super::row_storage::visit(tx, workload, "", Some("topics"), |_, key, source| {
        let position = source
            .decode()?
            .remove("number")
            .and_then(|value| value.as_i64())
            .ok_or_else(refuse)?;
        let values = tx
            .prepare_cached(
                "SELECT number,filed_at,activity,comment_count,comment_revision
             FROM row_topic_activity WHERE row_key=?1",
            )?
            .query_row([key], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .optional()?
            .ok_or_else(refuse)?;
        let (number, created, stamp, count, revision) = values;
        if number != position || stamp < created || created < 0 || count < 0 || revision < 0 {
            return Err(refuse());
        }
        let companion = json!({
            "createdAt":created,"lastActivityAt":stamp,"commentCount":count,"commentRevision":revision
        });
        super::row_storage::write(
            tx,
            workload,
            "",
            "activityClocks",
            key,
            companion.as_object(),
        )?;
        indexed += 1;
        Ok(true)
    })?;
    let retained = tx.query_row("SELECT count(*) FROM row_topic_activity", [], |row| {
        row.get::<_, usize>(0)
    })?;
    if indexed != retained {
        return Err(refuse());
    }
    tx.execute_batch(
        "DROP TRIGGER IF EXISTS row_topic_rank_insert;
         DROP TRIGGER IF EXISTS row_topic_rank_update;
         DROP TRIGGER IF EXISTS row_topic_rank_delete;
         DELETE FROM row_activity_rank WHERE workload='topics';
         DELETE FROM row_activity_bindings WHERE workload='topics';
         INSERT INTO row_window_page(workload,scope,window,actor,shown)
           SELECT workload,scope,'topics',actor,shown FROM row_window_page
           WHERE workload='topics' AND scope='' AND window='board'
           ON CONFLICT DO NOTHING;",
    )?;
    Ok(())
}
