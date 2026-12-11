//! Viewer checks over authenticated facts and a read's integrity floor.

use std::sync::Arc;

use crate::{
    Atom, FactoredLabel, IntegrityDerivation, IntegrityMatchEnv, IntegrityPattern, MemoPosition,
    Principal, integrity_satisfies_floor, make_principal,
};

/// Clearance for one event or delivery, using the time in its principal.
#[derive(Clone, Debug)]
pub struct Clearance {
    pub(crate) now: u64,
    pub(crate) position: MemoPosition,
    pub(crate) requirements: Arc<AccessRequirements>,
    derivations: Arc<[IntegrityDerivation]>,
}

#[derive(Debug, Eq, Hash, PartialEq)]
pub(crate) struct AccessRequirements {
    facts: Vec<Atom>,
    required_integrity: Vec<IntegrityPattern>,
}

impl Clearance {
    /// Captures the authenticated principal and the read's declared floor
    /// from the given policy and grant snapshots.
    pub fn new(
        principal: &Principal<'_>,
        required_integrity: &[IntegrityPattern],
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
            derivations: Arc::default(),
            position,
            requirements: Arc::new(AccessRequirements {
                facts,
                required_integrity,
            }),
        }
    }

    /// Attaches the verified derivations for this read and its acting principal.
    pub fn with_trust_closure(mut self, derivations: Arc<[IntegrityDerivation]>) -> Self {
        self.derivations = derivations;
        self
    }

    pub(crate) fn uses_trust_closure(&self) -> bool {
        !self.derivations.is_empty()
    }

    /// Requires both confidentiality clearance and the declared integrity floor.
    pub fn allows(&self, label: &FactoredLabel) -> bool {
        let principal = make_principal(self.now, &self.requirements.facts);
        // RULING-NEEDED: LABEL-92
        label.allows(&principal)
            && integrity_satisfies_floor(
                label.integrity(),
                &self.requirements.required_integrity,
                &IntegrityMatchEnv {
                    derivations: &self.derivations,
                },
            )
    }
}
