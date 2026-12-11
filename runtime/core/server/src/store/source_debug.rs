//! Plan-bound source coordinates for operator-only request guard refusals.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Program, Store, hash};
use crate::{Event, Failure, Result};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Map {
    digest: String,
    plan_digest: String,
    source_digest: String,
    sites: Vec<Site>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Site {
    event: String,
    instruction: usize,
    module: String,
    line: usize,
    column: usize,
}

pub(super) fn verify(program: &Program, source: Option<&str>, display: &Value) -> Result<()> {
    let Some(raw) = display.get("debug") else {
        return Ok(());
    };
    let invalid = || Failure::new(409, "Invalid source debug map");
    let map: Map = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
    let source = source.ok_or_else(invalid)?;
    let modules = display
        .get("sourceModules")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let source_identity = json!({"source":source,"sourceModules":modules});
    let mut canonical = raw.clone();
    canonical
        .as_object_mut()
        .ok_or_else(invalid)?
        .remove("digest");
    if map.plan_digest != program.digest
        || map.source_digest != hash(source_identity.to_string().as_bytes())
        || map.digest != hash(canonical.to_string().as_bytes())
        || map.sites.len() > 1024
    {
        return Err(invalid());
    }
    let mut seen = BTreeSet::new();
    let mut widths = BTreeMap::<&str, Vec<usize>>::new();
    for site in &map.sites {
        let coordinates = if site.module.is_empty() {
            source
        } else {
            modules[&site.module].as_str().ok_or_else(invalid)?
        };
        let lines = widths.entry(&site.module).or_insert_with(|| {
            coordinates
                .replace("\r\n", "\n")
                .split(['\n', '\r', '\u{2028}', '\u{2029}'])
                .map(|line| line.encode_utf16().count())
                .collect()
        });
        let width = site.line.checked_sub(1).and_then(|index| lines.get(index));
        if !seen.insert((&site.event, site.instruction))
            || program.plan["events"][&site.event][site.instruction]["op"] != "require"
            || site.column == 0
            || width.is_none_or(|width| site.column > *width)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_request_refusal_sites(
           workload TEXT NOT NULL, actor TEXT NOT NULL, verb TEXT NOT NULL,
           event_id TEXT NOT NULL, generation INTEGER NOT NULL, attribution TEXT NOT NULL,
           PRIMARY KEY(workload,actor,verb,event_id,generation)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn record(
    tx: &Transaction<'_>,
    program: &Program,
    event: &Event,
    actor: &str,
    index: usize,
) -> Result<()> {
    let map = &program.display["debug"];
    let Some(site) = map["sites"].as_array().and_then(|sites| {
        sites
            .iter()
            .find(|site| site["event"] == event.action && site["instruction"] == index)
    }) else {
        return Ok(());
    };
    let note = json!({
        "kind":"request_guard","planDigest":program.digest,"mapDigest":map["digest"],
        "sourceDigest":map["sourceDigest"],"site":site,
    });
    tx.execute(
        "INSERT INTO crr_request_refusal_sites VALUES(
            ?1,?2,?3,?4,(SELECT generation FROM writer_meta WHERE singleton=1),?5)",
        params![
            event.workload,
            actor,
            event.action,
            event.id.to_string(),
            note.to_string()
        ],
    )?;
    Ok(())
}

impl Store {
    pub(crate) fn request_refusal_site(
        &self,
        workload: &str,
        actor: &str,
        verb: &str,
        event: Uuid,
        generation: i64,
    ) -> Result<Value> {
        let record: String = self
            .db
            .query_row(
                "SELECT attribution FROM crr_request_refusal_sites
             WHERE workload=?1 AND actor=?2 AND verb=?3 AND event_id=?4 AND generation=?5",
                params![workload, actor, verb, event.to_string(), generation],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Failure::new(404, "No source attribution"))?;
        let mut reply: Value = serde_json::from_str(&record)?;
        reply["generation"] = json!(generation);
        Ok(reply)
    }
}
