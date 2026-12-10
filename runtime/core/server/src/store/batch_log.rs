//! One record per committed batch with new receipts. An absent row has a null prior value.

use std::collections::{BTreeMap, btree_map::Entry};

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::Value;
use uuid::Uuid;

use crate::{Failure, Result};

#[derive(Default)]
pub(super) struct BatchLog {
    space: Option<(String, String)>,
    events: Vec<(String, Uuid)>,
    prior_rows: BTreeMap<String, BTreeMap<String, Option<Value>>>,
}

impl BatchLog {
    pub(super) fn admit(
        &mut self,
        workload: &str,
        scope: &str,
        actor: &str,
        id: Uuid,
    ) -> Result<()> {
        let (name, partition) = self
            .space
            .get_or_insert_with(|| (workload.into(), scope.into()));
        if name != workload || partition != scope {
            return Err(Failure::new(500, "A batch must target one space"));
        }
        self.events.push((actor.into(), id));
        Ok(())
    }

    pub(super) fn remember(
        &mut self,
        tx: &Transaction<'_>,
        name: &str,
        scope: &str,
        table: &str,
        key: &str,
    ) -> Result<()> {
        let Entry::Vacant(entry) = self
            .prior_rows
            .entry(table.into())
            .or_default()
            .entry(key.into())
        else {
            return Ok(());
        };
        let prior: Option<String> = tx
            .query_row(
                "SELECT body FROM rows WHERE workload=? AND scope=? AND relation=? AND row_key=?",
                params![name, scope, table, key],
                |row| row.get(0),
            )
            .optional()?;
        entry.insert(prior.map(|body| serde_json::from_str(&body)).transpose()?);
        Ok(())
    }

    pub(super) fn commit(self, tx: Transaction<'_>) -> Result<()> {
        if let Some((name, scope)) = self.space {
            tx.execute(
                "INSERT INTO event_batches(workload,scope,events,prior_rows) VALUES (?,?,?,?)",
                params![
                    name,
                    scope,
                    serde_json::to_string(&self.events)?,
                    serde_json::to_string(&self.prior_rows)?
                ],
            )?;
            tx.commit()?;
        } else {
            // An exact replay or pre-admission refusal adds no durable state.
            tx.rollback()?;
        }
        Ok(())
    }
}
