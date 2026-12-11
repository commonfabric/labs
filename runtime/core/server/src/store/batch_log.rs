//! One record per committed batch with new receipts. An absent row has a null prior value.

use std::collections::{BTreeMap, btree_map::Entry};

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::Value;

use crate::{Failure, Result};

#[derive(Default)]
pub(super) struct BatchLog {
    pub(super) image: std::cell::RefCell<super::image::PartitionImage>,
    space: Option<(String, String)>,
    events: Vec<String>,
    rule_receipt: bool,
    prior_rows: BTreeMap<String, BTreeMap<String, Option<Value>>>,
}

impl BatchLog {
    pub(super) fn with_image(image: super::image::PartitionImage) -> Self {
        Self {
            image: image.into(),
            ..Self::default()
        }
    }

    pub(super) fn admit(&mut self, workload: &str, scope: &str, ingress: u64) -> Result<()> {
        let (name, partition) = self
            .space
            .get_or_insert_with(|| (workload.into(), scope.into()));
        if name != workload || partition != scope {
            return Err(Failure::new(500, "A batch must target one space"));
        }
        self.events.push(ingress.to_string());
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

    pub(super) fn retain_rule_receipt(&mut self) {
        self.rule_receipt = true;
    }

    pub(super) fn commit(self, tx: Transaction<'_>) -> Result<super::image::PartitionImage> {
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
            #[cfg(test)]
            super::crash_tests::point("batch-log");
            tx.commit()?;
            #[cfg(test)]
            super::crash_tests::point("durable");
        } else if self.rule_receipt {
            tx.commit()?;
        } else {
            // An exact replay or pre-admission refusal adds no durable state.
            tx.rollback()?;
        }
        Ok(self.image.into_inner())
    }
}
