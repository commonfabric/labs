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
    commit(
        store,
        input,
        super::RECOVER_TARGET,
        target,
        overlay,
        Some(policy),
    )?;
    Ok(report)
}

/// Commits the history operation and its released result as one client event.
/// A recovery can change every row of the space, and the postings would count
/// against the bound of its one commit. The commit unpublishes the indexes.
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
    super::commit_event(store, event, overlay, policy, None, release(&report))?;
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
    let (overlay, report) = restore(store, target, input.now_ms, Some((&mut policy, input)))?;
    if !policy.failures.is_empty() {
        return Err(Error::RecoveryRefused(RecoveryRefusalReport {
            target,
            failures: policy.failures,
        }));
    }
    Ok((overlay, policy, report))
}

/// Stages the writes that return every installed relation to its rows at
/// `target`, leaving out rows expired at `now_ms`. Every restore supplies
/// the original defaults for columns added after `target`. An owner's
/// recovery checks each write against current policy and attributes the
/// restored values to the owner (LIFE-19). The defaults carry no writer
/// evidence (LIFE-6).
pub(super) fn restore(
    store: &Store,
    target: u64,
    now_ms: i64,
    mut owner: Option<(&mut Policy, Input)>,
) -> Result<(EventOverlay, RecoveryReport)> {
    at_batch(store, target, |snapshot, generation, head| {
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
            let expired =
                |row: &crate::binding::Row| row.expiry.is_some_and(|t| t.expired_at_ms(now_ms));
            for live in snapshot.scan_relation(relation)? {
                if rows.get(&live.id).is_none_or(expired) {
                    if let Some((policy, input)) = &mut owner {
                        policy.delete(store, relation, &live, &author(*input))?;
                    }
                    overlay.deletes.push((relation, live.id));
                }
            }
            let later = snapshot.later_columns(relation, target)?;
            for (id, mut row) in rows {
                if expired(&row) {
                    report.expired.push(Location {
                        relation,
                        id,
                        field: None,
                    });
                    continue;
                }
                later.supply(&mut row);
                if !snapshot.accepts_row(relation, &row)? {
                    return Err(Error::LayoutChanged(Location {
                        relation,
                        id,
                        field: None,
                    }));
                }
                if let Some((policy, input)) = &mut owner {
                    let live = snapshot.get(relation, &id)?;
                    policy.prepare(
                        store,
                        relation,
                        &mut row,
                        live.as_ref(),
                        None,
                        Action::Restore(*input, &later),
                    )?;
                }
                overlay.upserts.push((relation, row));
            }
        }
        report.restored = overlay.upserts.len();
        report.removed = overlay.deletes.len();
        Ok((overlay, report))
    })
}
