//! Reverses a retained batch one independent field at a time.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    binding::{self, Row, Snapshot, Store},
    log::{self, EventOutcome, Header, PriorRowChange, PriorRowState, RebuiltState},
    members::Role,
    schema::{Index, Value},
    sequencer::{ChangeWindow, DeriveHook, EventOverlay, read_changes},
};

use super::{
    Error, Input, Location, Result, at_batch, authorize, commit, encode,
    policy::{Action, Policy},
};

/// Why the operation left a row or field as it was.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SkipReason {
    ModifiedSince { by_batch: u64 },
    LiveMismatch,
    Policy,
}

/// A missing field ID represents an indivisible creation or deletion.
#[derive(Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct UndoReport {
    pub batch: u64,
    pub restored: Vec<Location>,
    pub skipped: Vec<(Location, SkipReason)>,
}

/// Submits a new event even when every change conflicts. The resulting
/// record can itself be undone with another admitted input.
pub fn undo(store: &mut Store, target: u64, input: Input) -> Result<UndoReport> {
    let (mut overlay, policy, report) = prepare(store, target, input)?;
    overlay.commit_decision = EventOutcome::Accepted(encode(&report)?);
    commit(
        store,
        input,
        super::UNDO_TARGET,
        target,
        overlay,
        Some(policy),
    )?;
    Ok(report)
}

/// Commits the history operation and its released result as one client event.
/// The hook writes the text index entries of the changed rows. Without one
/// the commit unpublishes the indexes over their collections.
pub fn undo_event(
    store: &mut Store,
    target: u64,
    event: &crate::space::SpaceEvent<'_>,
    derive: Option<&mut dyn DeriveHook>,
    release: impl FnOnce(&UndoReport) -> crate::space::SpaceResult,
) -> Result<UndoReport> {
    let input = Input {
        actor: event.admission.principal(),
        ingress: event.admission.ingress(),
        now_ms: event.now_ms,
        plan_hash: [0; 32],
    };
    let (overlay, policy, report) = prepare(store, target, input)?;
    super::commit_event(store, event, overlay, policy, derive, release(&report))?;
    Ok(report)
}

fn prepare(store: &Store, target: u64, input: Input) -> Result<(EventOverlay, Policy, UndoReport)> {
    authorize(store, input.actor, Role::Writer)?;
    let mut policy = Policy::load(store, &Default::default())?;
    let (overlay, report) = at_batch(store, target, |snapshot, generation, head| {
        if target == 0 {
            return Err(Error::NoEventAtGenesis);
        }
        let read = |batch| {
            log::read_batch(snapshot, generation, batch)?
                .ok_or(binding::Error::Format("Gap in retained history"))
        };
        let record = read(target)?;
        let mut live = RebuiltState::new();
        let mut edits = BTreeMap::new();
        for change in &record.prior_rows {
            let rows = live.entry(change.relation).or_default();
            if let Some(row) = snapshot.get(change.relation, &change.id)? {
                rows.insert(change.id, row);
            }
            edits.insert((change.relation, change.id), Edits::default());
        }
        let mut state = live.clone();
        // LIFE-18. Rewind in descending order. A later change still counts
        // when a further edit put the original value back.
        for batch in (target + 1..=head).rev() {
            let later = read(batch)?;
            for change in later.prior_rows {
                let Some(edit) = edits.get_mut(&(change.relation, change.id)) else {
                    continue;
                };
                let rows = state.get_mut(&change.relation).unwrap();
                let id = change.id;
                let after = rows.get(&id).cloned();
                if edit.any.is_none() {
                    edit.mismatch =
                        !matches_position(snapshot, &later.header, &change, after.as_ref())?;
                }
                log::apply(snapshot.db(), rows, change)?;
                edit.record(batch, rows.get(&id), after.as_ref());
            }
        }
        let mut report = UndoReport {
            batch: head + 1,
            ..Default::default()
        };
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let mut columns = BTreeMap::new();
        for change in record.prior_rows {
            let key = (change.relation, change.id);
            let (relation, id) = key;
            if let std::collections::btree_map::Entry::Vacant(entry) = columns.entry(relation) {
                entry.insert(snapshot.later_columns(relation, target)?);
            }
            let later = &columns[&relation];
            let edit = &edits[&key];
            let current = live[&relation].get(&id);
            let rows = state.get_mut(&relation).unwrap();
            let after = rows.get(&id).cloned();
            let after = after.as_ref();
            let location = Location {
                relation,
                id,
                field: None,
            };
            let valid = if edit.any.is_none() {
                matches_position(snapshot, &record.header, &change, current)?
            } else {
                !edit.mismatch
            };
            let written = match &change.prior {
                PriorRowState::Absent => None,
                PriorRowState::Existed(row) => {
                    Some(row.changed_fields.keys().copied().collect::<BTreeSet<_>>())
                }
            };
            let sender = change.sender;
            let created = written.is_none();
            log::apply(snapshot.db(), rows, change)?;
            let before = rows.get(&id);
            let start = report.restored.len();
            let staged = policy.staged_count();
            if created || after.is_none() || sender.is_some() {
                if !report.allow(
                    location,
                    edit.any,
                    valid && after == current && (after.is_some() || before.is_some()),
                ) {
                    continue;
                }
                if let Some(prior) = before {
                    let mut row = prior.clone();
                    later.supply(&mut row);
                    if !snapshot.accepts_row(relation, &row)? {
                        return Err(Error::LayoutChanged(location));
                    }
                    let result = policy.prepare(
                        store,
                        relation,
                        &mut row,
                        current,
                        None,
                        Action::Undo(input.actor, later),
                    );
                    if !report.admit(&mut policy, start, staged, result)? {
                        continue;
                    }
                    if let Some(sender) = sender {
                        overlay.sender_origins.insert(key, sender.before);
                    }
                    overlay.upserts.push((relation, row));
                } else if let Some(row) = current {
                    if row.issuer.is_some_and(|issuer| issuer != input.actor.0) {
                        authorize(store, input.actor, Role::Owner)?;
                    }
                    let result = policy.delete(store, relation, row, Some(input.actor));
                    if !report.admit(&mut policy, start, staged, result)? {
                        continue;
                    }
                    overlay.deletes.push(key);
                }
                continue;
            }
            let before = before.unwrap();
            let after = after.unwrap();
            let mut selected = BTreeSet::new();
            let written = written.unwrap();
            let mut candidates = changed(before, after);
            candidates.extend(&written);
            // LIFE-18. A prior header lacks the labels of later columns, and
            // the live row those of retired ones. That absence does not mean
            // the original event wrote them.
            candidates.retain(|id| {
                !later.contains(*id) && (later.is_stored(*id) || written.contains(id))
            });
            for field in candidates {
                let conflict = edit
                    .row
                    .into_iter()
                    .chain(edit.fields.get(&field).copied())
                    .min();
                if report.allow(
                    Location {
                        field: Some(field),
                        ..location
                    },
                    conflict,
                    valid
                        && !same(field, before, after)
                        && current.is_some_and(|row| same(field, row, after))
                        // A retired column has lost a value that was new.
                        && (later.is_stored(field) || before.fields.contains_key(&field)),
                ) {
                    selected.insert(field);
                }
            }
            if selected.is_empty() {
                continue;
            }
            let mut row = current.unwrap().clone();
            for &field in &selected {
                restore(&mut row.fields, &before.fields, field);
                restore(&mut row.field_labels, &before.field_labels, field);
                restore(&mut row.reference_labels, &before.reference_labels, field);
                // An index uses the header's link for a reference without
                // its own labels. This row keeps the current header.
                if before.labels.link != row.labels.link
                    && matches!(
                        before.fields.get(&field),
                        Some(crate::schema::Value::Ref(_))
                    )
                {
                    row.reference_labels
                        .entry(field)
                        .or_insert(crate::binding::ReferenceLabels {
                            link: before.labels.link,
                            supplier: 0,
                            requirement: 0,
                        });
                }
            }
            let result = policy.prepare(
                store,
                relation,
                &mut row,
                current,
                Some((before, &selected)),
                Action::Undo(input.actor, later),
            );
            if report.admit(&mut policy, start, staged, result)? {
                overlay.upserts.push((relation, row));
            }
        }
        Ok((overlay, report))
    })?;
    Ok((overlay, policy, report))
}

/// The inverse log starts at the live row. Independently check its version
/// and the durable arrival or departure at the last logged write to this ID.
fn matches_position(
    snapshot: &Snapshot<'_>,
    header: &Header,
    change: &PriorRowChange,
    live: Option<&Row>,
) -> Result<bool> {
    let (partition, owner, visibility) = match (live, &change.prior) {
        (Some(row), _) => (row.partition, row.owner, &row.visibility),
        (None, PriorRowState::Existed(prior)) => (
            prior.prior_header.partition,
            prior.prior_header.owner,
            &prior.prior_visibility,
        ),
        (None, PriorRowState::Absent) => return Ok(false),
    };
    let position = if partition == 0 {
        header.space_position
    } else {
        header
            .partition_positions
            .get(&partition)
            .copied()
            .unwrap_or(0)
    };
    if position == 0 || live.is_some_and(|row| u64::try_from(row.version) != Ok(position)) {
        return Ok(false);
    }
    let Some(&visibility) = visibility.get(&Index::Owner) else {
        return Ok(false);
    };
    let key = [Some(Value::Ref(owner))];
    let changes = read_changes(
        snapshot,
        change.relation,
        ChangeWindow {
            index: Index::Owner,
            partition,
            visibility,
            lower: &key,
            upper: &key,
            after: position - 1,
        },
    )?;
    Ok(changes.iter().any(|entry| {
        entry.id == change.id && entry.position == position && entry.present == live.is_some()
    }))
}

impl UndoReport {
    /// All selected fields of a row share its header and index entries.
    /// A failed check leaves the whole row in place.
    fn admit(
        &mut self,
        policy: &mut Policy,
        start: usize,
        staged: usize,
        result: Result<()>,
    ) -> Result<bool> {
        match result {
            Ok(()) if policy.failures.is_empty() => return Ok(true),
            Ok(()) | Err(Error::WriteDenied(_) | Error::Label(..)) => (),
            Err(error) => return Err(error),
        }
        policy.discard_since(staged);
        self.skipped.extend(
            self.restored
                .drain(start..)
                .map(|at| (at, SkipReason::Policy)),
        );
        Ok(false)
    }

    fn allow(&mut self, location: Location, conflict: Option<u64>, matches: bool) -> bool {
        let reason = if let Some(by_batch) = conflict {
            SkipReason::ModifiedSince { by_batch }
        } else if !matches {
            SkipReason::LiveMismatch
        } else {
            self.restored.push(location);
            return true;
        };
        self.skipped.push((location, reason));
        false
    }
}

#[derive(Default)]
struct Edits {
    mismatch: bool,
    any: Option<u64>,
    row: Option<u64>,
    fields: BTreeMap<u32, u64>,
}

impl Edits {
    fn record(&mut self, batch: u64, before: Option<&Row>, after: Option<&Row>) {
        self.any = Some(batch);
        if let (Some(before), Some(after)) = (before, after) {
            for field in changed(before, after) {
                self.fields.insert(field, batch);
            }
        } else {
            self.row = Some(batch);
        }
    }
}

fn same(field: u32, a: &Row, b: &Row) -> bool {
    a.fields.get(&field) == b.fields.get(&field)
        && a.field_labels.get(&field) == b.field_labels.get(&field)
        && a.reference_labels.get(&field) == b.reference_labels.get(&field)
}

fn changed(before: &Row, after: &Row) -> BTreeSet<u32> {
    [before, after]
        .into_iter()
        .flat_map(|row| {
            row.fields
                .keys()
                .chain(row.field_labels.keys())
                .chain(row.reference_labels.keys())
        })
        .copied()
        .filter(|&field| !same(field, before, after))
        .collect()
}

fn restore<T: Clone>(current: &mut BTreeMap<u32, T>, prior: &BTreeMap<u32, T>, field: u32) {
    if let Some(value) = prior.get(&field) {
        current.insert(field, value.clone());
    } else {
        current.remove(&field);
    }
}
