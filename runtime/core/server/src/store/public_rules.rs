//! SQLite admission and receipts for configured same-host public rules.

use commonfabric_core_kernel::Label;
use commonfabric_core_store::public_feed::{self as feed, Change};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};

use super::{Program, Store, Turn};
use crate::{Event, Failure, Result, rules::Rule, session_role::Session};

pub(super) fn install(db: &Connection) -> Result<()> {
    feed::install(db).map_err(Failure::internal)
}

fn identity(db: &Connection) -> Result<String> {
    Ok(db.query_row(
        "SELECT store_id FROM writer_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

impl Store {
    pub(crate) fn pending_public_rule(&mut self) -> Result<Option<Change>> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let next = feed::pending(&tx, &identity(&tx)?, 1)
            .map_err(Failure::internal)?
            .into_iter()
            .next();
        tx.commit()?;
        Ok(next)
    }

    pub(crate) fn ack_public_rule(&mut self, event: &Change, outcome: &[u8]) -> Result<()> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        feed::acknowledge(&tx, event, outcome).map_err(Failure::internal)?;
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn stage(
    tx: &Transaction<'_>,
    rules: &[Rule],
    event: &Event,
    actor: &Session,
    ingress: u64,
    prior_hops: u32,
) -> Result<()> {
    let mut source = None;
    for (index, rule) in rules.iter().enumerate().filter(|(_, rule)| {
        rule.source_workload == event.workload
            && rule.source_action == event.action
            && rule.source_actor == actor.id
    }) {
        let origin = match source.as_ref() {
            Some(known) => known,
            None => source.insert(identity(tx)?),
        };
        let arguments = rule.arguments(&event.args);
        let change = Change {
            source: origin.clone(),
            position: ingress.try_into().map_err(Failure::internal)?,
            ordinal: index.try_into().map_err(Failure::internal)?,
            target: rule.target.clone(),
            operation: rule.digest()?,
            actor: rule.target_actor.clone(),
            hops: prior_hops.saturating_add(1).min(feed::MAX_HOPS),
            payload: serde_json::to_vec(&arguments)?,
        };
        feed::enqueue(tx, &change, &Label::default()).map_err(Failure::internal)?;
        if prior_hops >= feed::MAX_HOPS || arguments.is_none() {
            let code = if arguments.is_none() {
                "invalid_public_arguments"
            } else {
                "hop_limit"
            };
            let terminal = json!({"status":422,"reply":{"ok":false,"error":{"code":code}}});
            feed::acknowledge(tx, &change, &serde_json::to_vec(&terminal)?)
                .map_err(Failure::internal)?;
        }
    }
    Ok(())
}

pub(super) fn is_public(program: &Program) -> bool {
    !program.private_space
        && program.compiled.all_rows_visible()
        && !program.compiled.has_scheduled_effects()
}

pub(super) fn retained(tx: &Transaction<'_>, event: &Change) -> Result<Option<Turn>> {
    let Some(bytes) = feed::completed(tx, event).map_err(Failure::internal)? else {
        return Ok(None);
    };
    let retained: Value = serde_json::from_slice(&bytes)?;
    let status = retained["status"]
        .as_u64()
        .and_then(|status| u16::try_from(status).ok())
        .ok_or_else(|| Failure::new(500, "Invalid retained public-rule outcome"))?;
    Ok(Some(Turn {
        status,
        reply: retained["reply"].clone(),
        change: None,
    }))
}

pub(super) fn retain(tx: &Transaction<'_>, event: &Change, outcome: Result<Turn>) -> Result<Turn> {
    let turn = match outcome {
        Ok(turn) => turn,
        Err(error) if error.status.is_server_error() => return Err(error),
        Err(error) => Turn {
            status: error.status.as_u16(),
            reply: json!({"ok":false,"error":{"code":error.status.as_u16()}}),
            change: None,
        },
    };
    feed::record_completion(
        tx,
        event,
        &serde_json::to_vec(&json!({
            "status":turn.status, "reply":turn.reply,
        }))?,
    )
    .map_err(Failure::internal)?;
    Ok(turn)
}
