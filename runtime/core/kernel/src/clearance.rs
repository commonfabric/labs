//! Viewer checks over authenticated facts and a read's integrity floor.

use std::sync::Arc;

use crate::{Atom, FactoredLabel, IntegrityAtom, MemoPosition, Principal, make_principal};

/// Clearance for one event or delivery, using the time in its principal.
#[derive(Clone, Debug)]
pub struct Clearance {
    pub(crate) now: u64,
    pub(crate) position: MemoPosition,
    pub(crate) requirements: Arc<AccessRequirements>,
}

#[derive(Debug, Eq, Hash, PartialEq)]
pub(crate) struct AccessRequirements {
    facts: Vec<Atom>,
    required_integrity: Vec<IntegrityAtom>,
}

impl Clearance {
    /// Captures the authenticated principal and the read's declared floor
    /// from the given policy and grant snapshots.
    pub fn new(
        principal: &Principal<'_>,
        required_integrity: &[IntegrityAtom],
        position: MemoPosition,
    ) -> Self {
        let mut facts = principal.facts.to_vec();
        facts.sort_unstable();
        facts.dedup();
        let mut required_integrity = required_integrity.to_vec();
        required_integrity.sort_unstable();
        required_integrity.dedup();
        Self {
            now: principal.now,
            position,
            requirements: Arc::new(AccessRequirements {
                facts,
                required_integrity,
            }),
        }
    }

    /// Requires both confidentiality clearance and the declared integrity floor.
    pub fn allows(&self, label: &FactoredLabel) -> bool {
        let principal = make_principal(self.now, &self.requirements.facts);
        // RULING-NEEDED: An integrity a reader requires
        // The direct atom-pattern match from §8.12.4.1 applies to a read.
        // An omitted optional parameter puts no constraint on the witness.
        label.allows(&principal)
            && self.requirements.required_integrity.iter().all(|required| {
                label
                    .integrity()
                    .iter()
                    .any(|witness| matches(required, witness))
            })
    }
}

fn matches(required: &IntegrityAtom, witness: &IntegrityAtom) -> bool {
    match (required, witness) {
        (
            IntegrityAtom::AuthoredBy {
                sender,
                message_id: None,
            },
            IntegrityAtom::AuthoredBy { sender: author, .. },
        ) => sender == author,
        _ => required == witness,
    }
}
