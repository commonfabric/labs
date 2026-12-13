//! Restores the complete installed relation catalog in one owner input.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::{
    binding::Store,
    log::{self, EventOutcome},
    members::Role,
    sequencer::EventOverlay,
};

use super::{
    Error, FloorFailure, Input, Location, Result, at_batch, authorize, commit, encode,
    policy::{Action, Policy, author},
};

/// Every candidate that failed the live integrity check.
#[derive(Debug, Eq, PartialEq)]
pub struct RecoveryRefusalReport {
    pub target: u64,
    pub failures: Vec<FloorFailure>,
}

/// Expired rows are reported even when already absent from the live space.
#[derive(Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecoveryReport {
    pub batch: u64,
    pub restored: usize,
    pub removed: usize,
    pub expired: Vec<Location>,
}

/// Checks the whole candidate set before opening a writer epoch.
pub fn recover(store: &mut Store, target: u64, input: Input) -> Result<RecoveryReport> {
    // LIFE-24. The exclusive store borrow holds admission through commit.
    // RULING-PENDING(LIFE-24)
    authorize(store, input.actor, Role::Owner)?;
    let mut policy = Policy::load(store, &Default::default())?;
    let (mut overlay, report) = at_batch(store, target, |snapshot, generation, head| {
        let state = log::rebuild_at_batch(snapshot, generation, target, &snapshot.relations())?;
        let mut report = RecoveryReport {
            batch: head + 1,
            ..Default::default()
        };
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        for (relation, rows) in state {
            let expired = |row: &crate::binding::Row| row.expiry.is_some_and(|t| t <= input.now_ms);
            for live in snapshot.scan_relation(relation)? {
                if rows.get(&live.id).is_none_or(expired) {
                    policy.delete(relation, &live, &author(input))?;
                    overlay.deletes.push((relation, live.id));
                }
            }
            for (id, mut row) in rows {
                if expired(&row) {
                    report.expired.push(Location {
                        relation,
                        id,
                        field: None,
                    });
                    continue;
                }
                let live = snapshot.get(relation, &id)?;
                policy.prepare(
                    relation,
                    &mut row,
                    live.as_ref(),
                    None,
                    Action::Restore(input),
                )?;
                overlay.upserts.push((relation, row));
            }
        }
        report.restored = overlay.upserts.len();
        report.removed = overlay.deletes.len();
        Ok((overlay, report))
    })?;
    if !policy.failures.is_empty() {
        return Err(Error::RecoveryRefused(RecoveryRefusalReport {
            target,
            failures: policy.failures,
        }));
    }
    overlay.commit_decision = EventOutcome::Accepted(encode(&report)?);
    commit(store, input, b"history/recover", target, overlay, policy)?;
    Ok(report)
}
