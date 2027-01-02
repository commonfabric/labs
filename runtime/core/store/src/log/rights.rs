//! What later commits did to the rights over the rows that a read has found.

use std::collections::BTreeSet;

use super::{PlaneRecord, PriorRow, PriorRowState, read_batch};
use crate::{
    LabelClassId,
    binding::{Result, Row, Snapshot},
};

/// What the commits after one position changed that can decide who may see the
/// rows of that position.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LaterRights {
    /// The last commit that this covers.
    pub through: u64,
    /// Whether the space itself changed: its members, plans, instances or what
    /// is bound to their inputs.
    pub administered: bool,
    /// Whether a row went to another owner, issuer or partition, or has another
    /// time limit or other integrity, or whether a part of it lost its own
    /// label.
    pub moved: bool,
    /// The labels that rows have now in places where they had others.
    pub classes: BTreeSet<LabelClassId>,
    /// The owners of the rows that changed, appeared or went away.
    pub owners: BTreeSet<[u8; 32]>,
}

impl LaterRights {
    /// Starts after the commit `through`.
    pub fn new(through: u64) -> Self {
        Self {
            through,
            ..Default::default()
        }
    }

    /// Adds the commits up to the position of `snapshot`. Returns false if the
    /// space no longer has the record of one of them, or was restored.
    pub fn extend(&mut self, snapshot: &Snapshot<'_>, generation: u64) -> Result<bool> {
        let head = snapshot.image_positions()?;
        if head.generation != generation || head.batch < self.through {
            return Ok(false);
        }
        while self.through < head.batch {
            let Some(record) = read_batch(snapshot, generation, self.through + 1)? else {
                return Ok(false);
            };
            self.administered |= record.plane_records.iter().any(|plane| match plane {
                PlaneRecord::Policy { .. }
                | PlaneRecord::Grant { .. }
                | PlaneRecord::Revocation { .. }
                | PlaneRecord::Membership { .. }
                | PlaneRecord::Space { .. } => true,
                PlaneRecord::ConsumedClaim { .. }
                | PlaneRecord::Text { .. }
                | PlaneRecord::ExternalInstance { .. } => false,
            });
            for change in record.prior_rows {
                let current = snapshot.get(change.relation, &change.id)?;
                self.owners.extend(current.as_ref().map(|row| row.owner));
                if let PriorRowState::Existed(prior) = change.prior {
                    self.owners.insert(prior.prior_header.owner);
                    if let Some(current) = current {
                        self.compare(&prior, &current);
                    }
                }
            }
            self.through += 1;
        }
        Ok(true)
    }

    fn compare(&mut self, prior: &PriorRow, current: &Row) {
        let before = &prior.prior_header;
        let (old, new) = (before.labels, current.labels);
        // Integrity can be what a policy asks for before it releases a value.
        self.moved |= before.owner != current.owner
            || before.issuer != current.issuer
            || before.partition != current.partition
            || before.expiry != current.expiry
            || old.integrity != new.integrity;
        let changed = [
            (old.declared, new.declared),
            (old.derived, new.derived),
            (old.existence, new.existence),
            (old.link, new.link),
        ]
        .into_iter()
        .filter(|(old, new)| old != new);
        self.classes.extend(changed.map(|(_, new)| new));
        for (field, new) in &current.field_labels {
            if prior.prior_field_labels.get(field) != Some(new) {
                self.classes.insert(*new);
            }
        }
        for (index, new) in &current.visibility {
            if prior.prior_visibility.get(index) != Some(new) {
                self.classes.insert(*new);
            }
        }
        for (field, new) in &current.reference_labels {
            let old = prior.prior_reference_labels.get(field);
            if old != Some(new) {
                self.classes.insert(new.link);
                self.moved |= old.is_some_and(|old| {
                    (old.supplier, old.requirement) != (new.supplier, new.requirement)
                });
            }
        }
        // Without a label of its own a field or a reference has another one.
        self.moved |= prior
            .prior_field_labels
            .keys()
            .any(|field| !current.field_labels.contains_key(field))
            || prior
                .prior_reference_labels
                .keys()
                .any(|field| !current.reference_labels.contains_key(field));
    }
}
