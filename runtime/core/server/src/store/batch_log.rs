//! One record per committed batch with new receipts. An absent row has a null prior value.

use std::collections::{BTreeMap, btree_map::Entry};

use rusqlite::{Transaction, params};
use serde_json::Value;

use crate::{Failure, Result};

#[derive(Default)]
pub(super) struct BatchLog {
    pub(super) image: std::cell::RefCell<super::image::PartitionImage>,
    target: Option<BatchTarget>,
    events: Vec<String>,
    rule_receipt: bool,
    prior_rows: BTreeMap<String, BTreeMap<String, Option<Value>>>,
}

struct BatchTarget {
    workload: String,
    scope: String,
    digest: String,
    lock_revision: Option<u64>,
}

impl BatchLog {
    pub(super) fn with_image(image: super::image::PartitionImage) -> Self {
        Self {
            image: image.into(),
            ..Self::default()
        }
    }

    pub(super) fn admit(
        &mut self,
        workload: &str,
        scope: &str,
        program: &super::Program,
        ingress: u64,
    ) -> Result<()> {
        let revision = program
            .field_lock
            .as_ref()
            .and_then(|lock| lock["revision"].as_u64());
        let target = self.target.get_or_insert_with(|| BatchTarget {
            workload: workload.into(),
            scope: scope.into(),
            digest: program.digest.clone(),
            lock_revision: revision,
        });
        if target.workload != workload
            || target.scope != scope
            || target.digest != program.digest
            || target.lock_revision != revision
        {
            return Err(Failure::new(
                500,
                "A batch must target one space and plan version",
            ));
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
        let prior = super::row_storage::seek(tx, name, scope, table, key)?;
        entry.insert(prior.map(Value::Object));
        Ok(())
    }

    pub(super) fn retain_rule_receipt(&mut self) {
        self.rule_receipt = true;
    }

    pub(super) fn commit(self, tx: Transaction<'_>) -> Result<super::image::PartitionImage> {
        if let Some(target) = self.target {
            let sequence: i64 = tx.query_row(
                "INSERT INTO event_batches(workload,scope,events,prior_rows) VALUES (?,?,?,?)
                 RETURNING sequence",
                params![
                    target.workload,
                    target.scope,
                    serde_json::to_string(&self.events)?,
                    serde_json::to_string(&self.prior_rows)?
                ],
                |row| row.get(0),
            )?;
            tx.execute(
                "INSERT INTO crr_batch_plan(sequence,digest,lock_revision) VALUES (?1,?2,?3)",
                params![sequence, target.digest, target.lock_revision],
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
