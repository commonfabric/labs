//! Rewinds a space's rows to a moment in time, as a host operation on a
//! store no server is serving, such as a copy restored from a snapshot.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::{binding::Store, events::PrincipalId, log};

use super::{Input, Location, Result, commit, encode, recovery::restore};

/// The principal a host operation records as its actor. No key's digest
/// is all zeros, so no member acts as it, and no grant names it.
pub const HOST: PrincipalId = PrincipalId([0; 32]);

/// What [`rewind_to_timestamp_ms`] found and wrote.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RewindReport {
    pub target_ms: i64,
    pub head_batch_before: u64,
    /// The latest retained batch whose time is at most `target_ms`, or the
    /// history floor when every retained batch is later.
    pub target_batch: u64,
    /// `head_batch_before - target_batch`: zero when nothing was rewound.
    pub rewound_batches: u64,
    /// The state as of `target_ms` precedes retained history, so the space
    /// holds the oldest retained state instead (LIFE-25).
    pub floor_hit: bool,
    /// The forward batch that wrote the rows back; `None` when nothing was
    /// rewound.
    pub batch: Option<u64>,
    pub restored: usize,
    pub removed: usize,
    /// Rows `target_batch` held whose expiry has passed by `now_ms`, which
    /// stay absent, as in a recovery (LIFE-24).
    pub expired: Vec<Location>,
}

/// Rolls the space's rows back to their state as of `target_ms`: those of
/// the latest retained batch whose time is at most `target_ms`, so a batch
/// at exactly `target_ms` is kept. A batch's time is its header's coarse
/// time, the one clock every batch carries; an event's admission time is
/// only per event, and a batch commits all of its events or none. Batch
/// times are compared one by one from the head, since a host's clock can
/// go back between batches.
///
/// When the head is not later than `target_ms` this writes nothing. When
/// every retained batch is later, it goes back to the history floor and
/// sets `floor_hit`; a floor of zero is the state before the first batch,
/// so reaching it is exact.
///
/// Otherwise it appends one forward batch at `now_ms` that writes every
/// installed relation back to its rows at the target batch, from the batch
/// log's prior values, as a recovery does. Like a recovery it leaves the
/// planes alone: grants, revocations, policies, plans and pending effects
/// stay as they are at the head (LIFE-20, LIFE-24).
///
/// Unlike a recovery (LIFE-24) no owner authorizes it, and its rows are not
/// fresh writes (LIFE-19): a host rewinding a store it holds offline acts
/// for no member, and its purpose is to reproduce the space as it was, so
/// each row returns exactly as recorded, labels and integrity included,
/// with no policy check (LIFE-87). Recording an owner as the actor would
/// claim a write no owner made, so the batch records one `history/rewind`
/// input by [`HOST`], with this report as its outcome. Its ingress identifier is
/// reserved above the space's bound first, as admission reserves, and a
/// host that keeps a restore journal records the new bound there (SERVER-48).
pub fn rewind_to_timestamp_ms(
    store: &mut Store,
    target_ms: i64,
    now_ms: i64,
) -> Result<RewindReport> {
    let (head, target, floor_hit) = store.reader()?.read(|s| {
        let head = log::head_batch(s.db())?;
        let floor = log::history_floor(s)?;
        let mut batch = head;
        while batch > floor && log::batch_time(s, batch)? > target_ms {
            batch -= 1;
        }
        let floor_hit = batch == floor && floor > 0 && log::batch_time(s, floor)? > target_ms;
        Ok((head, batch, floor_hit))
    })?;
    let mut report = RewindReport {
        target_ms,
        head_batch_before: head,
        target_batch: target,
        rewound_batches: head - target,
        floor_hit,
        ..Default::default()
    };
    if target == head {
        return Ok(report);
    }
    let input = Input {
        actor: HOST,
        ingress: crate::events::reserve_one(store)?,
        now_ms,
        plan_hash: [0; 32],
        author: None,
    };
    let (mut overlay, restored) = restore(store, target, now_ms, None)?;
    report.batch = Some(restored.batch);
    report.restored = restored.restored;
    report.removed = restored.removed;
    report.expired = restored.expired;
    overlay.commit_decision = log::EventOutcome::Accepted(encode(&report)?);
    commit(store, input, super::REWIND_TARGET, target, overlay, None)?;
    Ok(report)
}
