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
    let (mut overlay, policy, report) = prepare(store, target, input)?;
    overlay.commit_decision = EventOutcome::Accepted(encode(&report)?);
    commit(store, input, super::RECOVER_TARGET, target, overlay, policy)?;
    Ok(report)
}

/// Commits the history operation and its released result as one client event.
pub fn recover_event(
    store: &mut Store,
    target: u64,
    event: &crate::space::SpaceEvent<'_>,
    release: impl FnOnce(&RecoveryReport) -> crate::space::SpaceResult,
) -> Result<RecoveryReport> {
    if event.review.is_none() {
        return Err(crate::binding::Error::Format("Recovery requires review").into());
    }
    let input = Input {
        actor: event.admission.principal(),
        ingress: event.admission.ingress(),
        now_ms: event.now_ms,
        plan_hash: [0; 32],
        author: None,
    };
    let (overlay, policy, report) = prepare(store, target, input)?;
    super::commit_event(store, event, overlay, policy, release(&report))?;
    Ok(report)
}

fn prepare(
    store: &Store,
    target: u64,
    input: Input,
) -> Result<(EventOverlay, Policy, RecoveryReport)> {
    // LIFE-24. The exclusive store borrow holds admission through commit.
    // RULING-PENDING(LIFE-24)
    authorize(store, input.actor, Role::Owner)?;
    let mut policy = Policy::load(store, &Default::default())?;
    let (overlay, report) = at_batch(store, target, |snapshot, generation, head| {
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let state = log::rebuild_with_senders(
            snapshot,
            generation,
            target,
            &snapshot.relations(),
            Some(&mut overlay.sender_origins),
        )?;
        let mut report = RecoveryReport {
            batch: head + 1,
            ..Default::default()
        };
        for (relation, rows) in state {
            let expired = |row: &crate::binding::Row| {
                row.expiry.is_some_and(|t| t.expired_at_ms(input.now_ms))
            };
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
    Ok((overlay, policy, report))
}
