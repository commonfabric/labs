//! Caller-private transcript index over admitted event and effect receipts.

use std::collections::BTreeMap;

use commonfabric_core_store::effects;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{Change, Program, Store};
use crate::{Failure, Result, authenticated};

const MAX_TURNS: i64 = 12;

#[derive(Clone)]
pub(crate) struct Binding {
    pub(crate) site: String,
    pub(crate) prompt: String,
    pub(crate) clear: String,
    pub(crate) stop: bool,
}

/// Extract bindings after the native template verifier has checked their plans.
pub(super) fn bindings(display: &Value, plan: &Value) -> BTreeMap<String, Binding> {
    fn visit(node: &Value, plan: &Value, found: &mut BTreeMap<String, Binding>) {
        if let Some(children) = node.as_array() {
            for child in children {
                visit(child, plan, found);
            }
        } else if let Some(object) = node.as_object() {
            if let (Some(send), Some(prompt), Some(clear)) = (
                node["effectDialog"].as_str(),
                node["prompt"].as_str(),
                node["clear"].as_str(),
            ) && let Some(site) = plan["events"][send]
                .as_array()
                .and_then(|steps| steps.iter().find(|step| step["op"] == "schedule"))
                .and_then(|step| step["site"].as_str())
            {
                found.insert(
                    send.into(),
                    Binding {
                        site: site.into(),
                        prompt: prompt.into(),
                        clear: clear.into(),
                        stop: node["stop"] == true,
                    },
                );
            }
            for name in ["children", "yes", "no", "item"] {
                if let Some(child) = object.get(name) {
                    visit(child, plan, found);
                }
            }
        }
    }

    let mut found = BTreeMap::new();
    visit(&display["template"], plan, &mut found);
    found
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_dialog_clear(
            workload TEXT NOT NULL, actor TEXT NOT NULL, site TEXT NOT NULL,
            ingress BLOB NOT NULL CHECK(length(ingress)=8),
            PRIMARY KEY(workload,actor,site)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_dialog_turn(
            workload TEXT NOT NULL, actor TEXT NOT NULL, site TEXT NOT NULL,
            ingress BLOB NOT NULL CHECK(length(ingress)=8),
            effect TEXT NOT NULL UNIQUE, verb TEXT NOT NULL, event TEXT NOT NULL,
            PRIMARY KEY(workload,actor,site,ingress)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn scope(workload: &str, actor: &str, site: &str) -> Change {
    Change {
        workload: workload.into(),
        scope: format!("{actor}/dialog/{site}"),
    }
}

pub(super) fn admit(
    tx: &Transaction<'_>,
    program: &Program,
    event: &crate::Event,
    actor: &str,
    ingress: u64,
    effect_id: Option<&str>,
) -> Result<Option<Change>> {
    let ingress = ingress.to_be_bytes();
    if let Some(effect) = effect_id
        && let Some(binding) = program.dialogs.get(&event.action)
    {
        tx.execute(
            "INSERT INTO crr_dialog_turn VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                event.workload,
                actor,
                binding.site,
                ingress,
                effect,
                event.action,
                event.id.to_string()
            ],
        )?;
        tx.execute(
            "DELETE FROM crr_dialog_turn
             WHERE workload=?1 AND actor=?2 AND site=?3 AND ingress IN
               (SELECT ingress FROM crr_dialog_turn
                WHERE workload=?1 AND actor=?2 AND site=?3
                ORDER BY ingress DESC LIMIT -1 OFFSET ?4)",
            params![event.workload, actor, binding.site, MAX_TURNS],
        )?;
        return Ok(Some(scope(&event.workload, actor, &binding.site)));
    }
    if let Some(binding) = program
        .dialogs
        .values()
        .find(|entry| entry.clear == event.action)
    {
        tx.execute(
            "INSERT INTO crr_dialog_clear VALUES(?1,?2,?3,?4)
             ON CONFLICT(workload,actor,site) DO UPDATE SET ingress=excluded.ingress",
            params![event.workload, actor, binding.site, ingress],
        )?;
        tx.execute(
            "DELETE FROM crr_dialog_turn
             WHERE workload=?1 AND actor=?2 AND site=?3 AND ingress<=?4",
            params![event.workload, actor, binding.site, ingress],
        )?;
        return Ok(Some(scope(&event.workload, actor, &binding.site)));
    }
    Ok(None)
}

pub(super) fn finished(tx: &Transaction<'_>, id: &str) -> Result<Option<Change>> {
    Ok(tx
        .query_row(
            "SELECT workload,actor,site FROM crr_dialog_turn WHERE effect=?1",
            [id],
            |row| {
                Ok(scope(
                    &row.get::<_, String>(0)?,
                    &row.get::<_, String>(1)?,
                    &row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?)
}

pub(super) fn authorize_stop(
    tx: &Transaction<'_>,
    binding: &Binding,
    workload: &str,
    actor: &str,
    id: &str,
) -> Result<()> {
    let visible: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_dialog_turn
         WHERE effect=?1 AND workload=?2 AND actor=?3 AND site=?4
           AND ingress>coalesce((SELECT ingress FROM crr_dialog_clear
                        WHERE workload=?2 AND actor=?3 AND site=?4), X''))",
        params![id, workload, actor, binding.site],
        |row| row.get(0),
    )?;
    if visible {
        Ok(())
    } else {
        Err(Failure::new(404, "Dialog turn unavailable"))
    }
}

impl Store {
    pub(crate) fn read_dialog(
        &mut self,
        token: Option<&str>,
        workload: &str,
        send: &str,
    ) -> Result<(Change, Value)> {
        let actor = authenticated(self, token)?;
        let binding = self
            .programs
            .get(workload)
            .and_then(|program| program.dialogs.get(send))
            .ok_or_else(|| Failure::new(404, "Dialog unavailable"))?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let mut query = tx.prepare(
            "SELECT t.effect,r.request,EXISTS(SELECT 1 FROM crr_effect_response e WHERE e.id=t.effect)
             FROM crr_dialog_turn t JOIN receipts r
               ON r.workload=t.workload AND r.scope='' AND r.actor=t.actor
               AND r.action=t.verb AND r.event_id=t.event
             WHERE t.workload=?1 AND t.actor=?2 AND t.site=?3
               AND t.ingress>coalesce((SELECT ingress FROM crr_dialog_clear
                        WHERE workload=?1 AND actor=?2 AND site=?3), X'')
             ORDER BY t.ingress LIMIT ?4",
        )?;
        let selected = query.query_map(
            params![workload, actor.id, binding.site, MAX_TURNS],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            },
        )?;
        let mut turns = Vec::new();
        for row in selected {
            let (effect, request, settled) = row?;
            let status =
                match effects::status(&tx, &effect, &actor.id, crate::effects::now() as u64) {
                    Ok(status) => status,
                    Err(effects::Error::Missing | effects::Error::Refused) => continue,
                    Err(error) => return Err(Failure::internal(error)),
                };
            let status = if !settled && status["kind"] == "cancelled" {
                json!({"kind":"stopping"})
            } else {
                status
            };
            let args = serde_json::from_str::<Value>(&request)?;
            let prompt = args[1][&binding.prompt]
                .as_str()
                .ok_or_else(|| Failure::internal("Invalid dialog receipt"))?;
            turns.push(json!({"id":effect,"prompt":prompt,"response":status}));
        }
        Ok((
            scope(workload, &actor.id, &binding.site),
            json!({"turns":turns}),
        ))
    }
}
