//! Adapts the pinned confidentiality join for scalar interpreter observations.

use commonfabric_core_kernel::{Confidentiality, join_confidentiality};

use super::LabelKernel;

/// Runs the scalar interpreter with pinned confidentiality semantics.
/// Integrity-bearing inputs use a separately supplied full label kernel.
pub struct ConfidentialityKernel;

impl LabelKernel for ConfidentialityKernel {
    type Label = Confidentiality;

    fn empty(&self) -> Self::Label {
        Vec::new()
    }

    fn join(&self, a: &Self::Label, b: &Self::Label) -> Option<Self::Label> {
        // The runtime's labels may repeat at every instruction. Deduplicating
        // identical clauses leaves the CNF unchanged before the next join.
        let mut joined = join_confidentiality(a, b);
        joined.sort();
        joined.dedup();
        Some(joined)
    }
}
