//! A checked, maintained order for the first rows of one public collection.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Program, row_storage,
    window_pager::{IndexedWindow, WindowViewer},
};
use crate::{Failure, Result};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Declaration {
    window: String,
    position: String,
    output: String,
    clock: Option<String>,
    clock_relation: Option<String>,
    clock_fields: Option<[String; 3]>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub(super) struct Window {
    output: String,
    window: String,
    relation: String,
    columns: BTreeMap<String, String>,
    position: String,
    clock: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clock_relation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clock_fields: Option<[String; 3]>,
    limit: i64,
}

const MAX_PUBLIC_WINDOW_ROWS: i64 = 256;

fn invalid() -> Failure {
    Failure::new(409, "Invalid checked public activity window")
}

impl Window {
    pub(super) fn verify(value: &Value, program: &Program, trusted: Option<&str>) -> Result<Self> {
        let spec: Declaration = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        if program.private_space
            || program.predict
            || program.plan["view"].get("windowPaging").is_some()
            || spec.output.is_empty()
            || !spec.output.as_bytes()[0].is_ascii_alphabetic()
            || !spec
                .output
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || spec.output.len() > 64
            || matches!(
                spec.output.as_str(),
                "key" | "issuer" | "constructor" | "prototype"
            )
        {
            return Err(invalid());
        }
        let windows = program.compiled.public_windows().ok_or_else(invalid)?;
        let window = windows
            .iter()
            .find(|window| window.output == spec.window)
            .ok_or_else(invalid)?;
        let limit = i64::from(
            window
                .limit
                .filter(|limit| (1..=MAX_PUBLIC_WINDOW_ROWS as u32).contains(limit))
                .ok_or_else(invalid)?,
        );
        let columns = window.projection.as_ref().ok_or_else(invalid)?;
        if columns.get("$key").map(String::as_str) != Some("$key")
            || columns.contains_key(&spec.output)
            || columns.values().any(|column| column == "issuer")
        {
            return Err(invalid());
        }
        let schema = &program.plan["tables"][&window.table]["fields"];
        let integer = |field: &str| {
            columns
                .get(field)
                .filter(|column| schema[*column] == "integer")
                .ok_or_else(invalid)
                .cloned()
        };
        let position = integer(&spec.position)?;
        let clock = if let Some(relation) = &spec.clock_relation {
            let field = spec.clock.as_ref().ok_or_else(invalid)?;
            let table = &program.plan["tables"][relation];
            if !program.compiled.all_rows_visible()
                || relation == &window.table
                || field == "issuer"
                || table["read"] != "all"
                || table["write"] != "writer"
                || table["fields"][field] != "integer"
            {
                return Err(invalid());
            }
            Some(field.clone())
        } else {
            spec.clock.as_deref().map(integer).transpose()?
        };
        if let Some(fields) = &spec.clock_fields {
            let relation = spec.clock_relation.as_ref().ok_or_else(invalid)?;
            let schema = &program.plan["tables"][relation]["fields"];
            if fields
                .iter()
                .any(|field| schema[field] != "integer" || Some(field) == clock.as_ref())
                || fields.iter().collect::<BTreeSet<_>>().len() != 3
            {
                return Err(invalid());
            }
        }
        if clock.is_none()
            && !(trusted == Some("topics")
                && super::topics_activity::supported(program)
                && window.table == "topics"
                && spec.window == "topics"
                && position == "number"
                && limit == 50
                && spec.output == "activity")
        {
            return Err(invalid());
        }
        Ok(Self {
            output: spec.output,
            window: spec.window,
            relation: window.table.clone(),
            columns: columns.clone(),
            position,
            clock,
            clock_relation: spec.clock_relation,
            clock_fields: spec.clock_fields,
            limit,
        })
    }

    fn pager(&self) -> IndexedWindow<'_> {
        let select = if self.clock.is_none() {
            "SELECT a.row_key,a.stamp,a.metadata,r.body
             FROM row_activity_rank AS a INDEXED BY row_activity_rank_order
             JOIN row_activity_bindings AS b ON b.workload=a.workload
             JOIN rows AS r ON r.workload=a.workload AND r.scope=''
               AND r.relation=json_extract(b.descriptor,'$.relation') AND r.row_key=a.row_key
             WHERE a.workload=?1 ORDER BY a.stamp DESC,a.position DESC,a.row_key LIMIT ?2 OFFSET ?3"
        } else {
            "SELECT row_key,stamp,metadata FROM row_activity_rank INDEXED BY row_activity_rank_order
             WHERE workload=?1 ORDER BY stamp DESC,position DESC,row_key LIMIT ?2 OFFSET ?3"
        };
        IndexedWindow {
            name: if self.clock.is_none() {
                "board"
            } else {
                &self.window
            },
            page_size: self.limit,
            by_workload: true,
            select,
        }
    }

    pub(super) fn authored_metadata(&self) -> bool {
        self.clock_fields.is_some()
    }

    pub(super) fn supplies_detail_for(&self, relation: &str) -> bool {
        self.relation == relation && self.authored_metadata()
    }

    pub(super) fn item_metadata(
        &self,
        db: &Connection,
        workload: &str,
        key: &str,
    ) -> Result<Option<Value>> {
        if super::has_cfc_metadata(db)? {
            return Err(Failure::new(
                409,
                "Public activity requires an unlabeled store",
            ));
        }
        let field: Option<String> = db
            .prepare_cached(
                "SELECT metadata FROM row_activity_rank WHERE workload=?1 AND row_key=?2",
            )?
            .query_row(params![workload, key], |row| row.get(0))
            .optional()?
            .flatten();
        field
            .map(|field| serde_json::from_str(&field))
            .transpose()
            .map_err(Into::into)
    }

    pub(super) fn project_search(
        &self,
        db: &Connection,
        workload: &str,
        search: &super::public_search::Binding,
        reply: &mut Value,
    ) -> Result<()> {
        if self.relation != search.relation()
            || matches!(
                self.output.as_str(),
                "body" | "title" | "number" | "position" | "score" | "spans" | "archive"
            )
            || super::has_cfc_metadata(db)?
        {
            return Ok(());
        }
        let hits = reply["hits"]
            .as_array_mut()
            .ok_or_else(|| Failure::internal("Missing public search hits"))?;
        if hits.is_empty() {
            return Ok(());
        }
        let keys: Vec<_> = hits
            .iter()
            .map(|hit| {
                hit["key"]
                    .as_str()
                    .ok_or_else(|| Failure::internal("Missing public search key"))
            })
            .collect::<Result<_>>()?;
        let mut rank = db.prepare_cached(
            "SELECT row_key,stamp,metadata FROM row_activity_rank
             WHERE workload=?1 AND row_key IN (SELECT value FROM json_each(?2))",
        )?;
        let mut rows = rank.query(params![workload, serde_json::to_string(&keys)?])?;
        let mut by_key = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let stamp: i64 = row.get(1)?;
            let metadata: Option<String> = row.get(2)?;
            let projection = match metadata {
                Some(metadata) => serde_json::from_str(&metadata)?,
                None => json!({"lastActivityAt":stamp}),
            };
            by_key.insert(key, projection);
        }
        for hit in hits {
            if let Some(metadata) = hit["key"].as_str().and_then(|key| by_key.remove(key)) {
                hit[&self.output] = metadata;
            }
        }
        Ok(())
    }

    pub(super) fn paging_field(&self) -> &'static str {
        if self.clock.is_none() {
            "topicPaging"
        } else {
            "windowPaging"
        }
    }

    pub(super) fn set_limit(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        actor: &str,
        shown: i64,
    ) -> Result<bool> {
        if self.clock.is_some() && (shown > MAX_PUBLIC_WINDOW_ROWS || super::has_cfc_metadata(tx)?)
        {
            return Err(Failure::new(
                422,
                "Public activity pages are unavailable at this limit",
            ));
        }
        self.pager().set_limit(
            tx,
            &WindowViewer {
                workload,
                scope: "",
                actor,
            },
            shown,
        )
    }

    pub(super) fn project(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        actor: &str,
        view: &mut Value,
    ) -> Result<()> {
        if self.clock.is_some() && super::has_cfc_metadata(tx)? {
            return Ok(());
        }
        let (rows, mut page) = self.pager().read(
            tx,
            &WindowViewer {
                workload,
                scope: "",
                actor,
            },
            |rank| {
                let key: String = rank.get(0)?;
                let row = if self.clock.is_none() {
                    let encoded: String = rank.get(3)?;
                    serde_json::from_str(&encoded)?
                } else {
                    row_storage::seek(tx, workload, "", &self.relation, &key)?.ok_or_else(|| {
                        Failure::internal("Activity index references a missing row")
                    })?
                };
                let mut projected = serde_json::Map::new();
                for (field, source) in &self.columns {
                    let value = if source == "$key" {
                        json!(key)
                    } else {
                        row.get(source).cloned().ok_or_else(|| {
                            Failure::internal("Activity row is missing a projected field")
                        })?
                    };
                    projected.insert(field.clone(), value);
                }
                let stamp: i64 = rank.get(1)?;
                let metadata: Option<String> = rank.get(2)?;
                let metadata = match metadata {
                    Some(metadata) => serde_json::from_str(&metadata)?,
                    None => json!({"lastActivityAt":stamp}),
                };
                projected.insert(self.output.clone(), metadata);
                Ok(Value::Object(projected))
            },
        )?;
        view[&self.window] = json!(rows);
        if self.clock.is_some()
            && page["shown"]
                .as_i64()
                .is_some_and(|size| size + self.limit > MAX_PUBLIC_WINDOW_ROWS)
        {
            page["more"] = json!(false);
        }
        view[self.paging_field()] = page;
        Ok(())
    }

    pub(super) fn apply(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        patches: &Value,
    ) -> Result<()> {
        let Some(clock) = &self.clock else {
            return Ok(());
        };
        let patches = patches
            .as_array()
            .ok_or_else(|| Failure::internal("Missing activity window patches"))?;
        if let Some(clock_relation) = &self.clock_relation {
            return self.apply_companion(tx, workload, patches, clock_relation, clock);
        }
        for patch in patches {
            if patch["table"] != self.relation {
                continue;
            }
            let key = patch["key"]
                .as_str()
                .ok_or_else(|| Failure::internal("Missing activity row key"))?;
            if patch["row"].is_null() {
                tx.execute(
                    "DELETE FROM row_activity_rank WHERE workload=?1 AND row_key=?2",
                    params![workload, key],
                )?;
            } else {
                self.put(tx, workload, key, clock, &patch["row"])?;
            }
        }
        Ok(())
    }

    fn apply_companion(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        patches: &[Value],
        clock_relation: &str,
        clock: &str,
    ) -> Result<()> {
        let mut touched = BTreeSet::new();
        for patch in patches {
            if patch["table"] == self.relation || patch["table"] == clock_relation {
                touched.insert(
                    patch["key"]
                        .as_str()
                        .ok_or_else(|| Failure::internal("Missing activity row key"))?,
                );
            }
        }
        for key in touched {
            let source = row_storage::seek(tx, workload, "", &self.relation, key)?;
            if let Some(source) = source {
                let (stamp, metadata) =
                    self.companion_stamp(tx, workload, key, clock_relation, clock)?;
                self.put_stamp(tx, workload, key, &Value::Object(source), stamp, metadata)?;
            } else {
                tx.execute(
                    "DELETE FROM row_activity_rank WHERE workload=?1 AND row_key=?2",
                    params![workload, key],
                )?;
            }
        }
        Ok(())
    }

    fn put(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        key: &str,
        clock: &str,
        row: &Value,
    ) -> Result<()> {
        let stamp = row[clock]
            .as_i64()
            .ok_or_else(|| Failure::internal("Missing activity clock"))?;
        self.put_stamp(tx, workload, key, row, Some(stamp), None)
    }

    fn put_stamp(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        key: &str,
        row: &Value,
        stamp: Option<i64>,
        metadata: Option<String>,
    ) -> Result<()> {
        let position = row[&self.position]
            .as_i64()
            .ok_or_else(|| Failure::internal("Missing activity position"))?;
        tx.execute(
            "INSERT INTO row_activity_rank(workload,row_key,position,stamp,metadata)
             VALUES (?1,?2,?3,?4,?5) ON CONFLICT(workload,row_key) DO UPDATE SET
             position=excluded.position,stamp=excluded.stamp,metadata=excluded.metadata",
            params![
                workload,
                key,
                position,
                stamp.unwrap_or(i64::MIN),
                metadata
                    .as_deref()
                    .or_else(|| stamp.is_none().then_some("{}"))
            ],
        )?;
        Ok(())
    }
    fn companion_stamp(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        key: &str,
        relation: &str,
        clock: &str,
    ) -> Result<(Option<i64>, Option<String>)> {
        let Some(companion) = row_storage::seek(tx, workload, "", relation, key)? else {
            return Ok((None, None));
        };
        let integer = |field: &str| {
            companion[field]
                .as_i64()
                .ok_or_else(|| Failure::internal("Missing activity clock field"))
        };
        let stamp = integer(clock)?;
        let metadata = self
            .clock_fields
            .as_ref()
            .map(|[created, count, revision]| {
                let mut metadata =
                    json!({"commentCount":integer(count)?,"commentRevision":integer(revision)?});
                let created = integer(created)?;
                if created > 0 {
                    metadata["createdAt"] = json!(created);
                }
                if stamp > 0 {
                    metadata["lastActivityAt"] = json!(stamp);
                }
                Ok::<_, Failure>(metadata.to_string())
            })
            .transpose()?;
        Ok((Some(stamp), metadata))
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_activity_bindings(
           workload TEXT PRIMARY KEY, descriptor TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_activity_rank(
           workload TEXT NOT NULL, row_key TEXT NOT NULL, position INTEGER NOT NULL,
           stamp INTEGER NOT NULL, metadata TEXT, PRIMARY KEY(workload,row_key)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_activity_rank_order
           ON row_activity_rank(workload,stamp DESC,position DESC,row_key);",
    )?;
    Ok(())
}

pub(super) fn bind(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let held: Option<String> = tx
        .query_row(
            "SELECT descriptor FROM row_activity_bindings WHERE workload=?1",
            [workload],
            |row| row.get(0),
        )
        .optional()?;
    let Some(window) = &program.activity_window else {
        if held.is_some() {
            return Err(Failure::new(
                409,
                "The stored activity window binding is missing",
            ));
        }
        return Ok(());
    };
    let descriptor = serde_json::to_string(window)?;
    if let Some(held) = held {
        if held != descriptor {
            return Err(Failure::new(
                409,
                "The stored activity window binding differs",
            ));
        }
        return Ok(());
    }
    if window.clock.is_some() {
        rebuild(tx, workload, program)?;
    } else {
        super::topics_activity::bind_rank(tx)?;
    }
    tx.execute(
        "INSERT INTO row_activity_bindings VALUES (?1,?2)",
        params![workload, descriptor],
    )?;
    Ok(())
}

pub(super) fn rebuild(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let Some(window) = &program.activity_window else {
        return Ok(());
    };
    let Some(clock) = &window.clock else {
        return Ok(());
    };
    tx.execute(
        "DELETE FROM row_activity_rank WHERE workload=?1",
        [workload],
    )?;
    row_storage::visit(tx, workload, "", Some(&window.relation), |_, key, row| {
        let source = Value::Object(row.decode()?);
        if let Some(relation) = &window.clock_relation {
            let (stamp, metadata) = window.companion_stamp(tx, workload, key, relation, clock)?;
            window.put_stamp(tx, workload, key, &source, stamp, metadata)?;
        } else {
            window.put(tx, workload, key, clock, &source)?;
        }
        Ok(true)
    })?;
    Ok(())
}
