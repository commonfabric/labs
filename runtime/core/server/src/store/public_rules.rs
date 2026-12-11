//! SQLite admission, generation and receipts for configured public rules.

use std::collections::BTreeSet;

use commonfabric_core_kernel::Label;
use commonfabric_core_store::public_feed::{self as feed, Change};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{Program, Store, Turn};
use crate::{Event, Failure, Result, rules::Rule, session_role::Session};

pub(super) fn install(db: &Connection) -> Result<()> {
    feed::install(db).map_err(Failure::internal)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_public_remote_generation (
            source TEXT NOT NULL, position INTEGER NOT NULL, ordinal INTEGER NOT NULL,
            generation INTEGER NOT NULL CHECK(generation>0),
            PRIMARY KEY(source,position,ordinal)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

fn identity(db: &Connection) -> Result<String> {
    Ok(db.query_row(
        "SELECT store_id FROM writer_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

fn generation(db: &Connection) -> Result<u64> {
    let generation = db.query_row(
        "SELECT generation FROM writer_meta WHERE singleton=1",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    generation.try_into().map_err(Failure::internal)
}

pub(crate) struct PendingRule {
    pub(crate) delivery: Change,
    pub(crate) generation: Option<(u64, u64)>,
}

impl Store {
    pub(crate) fn pending_public_rule(
        &mut self,
        operations: &BTreeSet<String>,
        removed: bool,
    ) -> Result<Option<PendingRule>> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let source = identity(&tx)?;
        let next = if removed {
            let mut after = String::new();
            loop {
                let Some(operation) = feed::next_pending_operation(&tx, &source, &after)
                    .map_err(Failure::internal)?
                else {
                    break None;
                };
                if !operations.contains(&operation) {
                    break feed::pending_for(&tx, &source, [operation.as_str()])
                        .map_err(Failure::internal)?;
                }
                after = operation;
            }
        } else {
            feed::pending_for(&tx, &source, operations.iter().map(String::as_str))
                .map_err(Failure::internal)?
        };
        let Some(delivery) = next else {
            return Ok(None);
        };
        let staged: Option<u64> = tx
            .query_row(
                "SELECT generation FROM row_public_remote_generation
             WHERE source=? AND position=? AND ordinal=?",
                params![delivery.source, delivery.position, delivery.ordinal],
                |row| row.get(0),
            )
            .optional()?;
        let generation = staged
            .map(|staged| generation(&tx).map(|current| (staged, current)))
            .transpose()?;
        tx.commit()?;
        Ok(Some(PendingRule {
            delivery,
            generation,
        }))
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
        if rule.remote.is_some() {
            tx.execute(
                "INSERT INTO row_public_remote_generation VALUES(?,?,?,?)",
                params![
                    change.source,
                    change.position,
                    change.ordinal,
                    generation(tx)?
                ],
            )?;
        }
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
    program.session_plan.is_none()
        && !program.private_space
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
