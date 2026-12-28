//! Resolves verified result bounds in the current policy dictionary.

use super::*;

/// Trusted per-function measurements. These counts can reveal control flow.
#[derive(Default, Debug)]
pub struct DerivationCounters {
    counts: std::cell::RefCell<PlanTable<FunctionId, ResultCounts>>,
}

/// The result of comparing resolved derivations with live observations.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ResultCounts {
    /// Verified bounds resolved for completed results.
    pub resolved: u64,
    /// Clearance checks reused for both the result and work.
    pub reused: u64,
}

impl DerivationCounters {
    /// Returns zero counts for functions without a consumed derivation.
    pub fn function(&self, id: FunctionId) -> ResultCounts {
        self.counts.borrow().get(&id).copied().unwrap_or_default()
    }
}

impl Evaluator<'_> {
    /// Resolves only verifier-issued expressions for completed calls.
    /// The caller compares the full timed label with both live observations.
    pub(crate) fn result_bound(
        &self,
        function: FunctionId,
        labels: &mut LabelDictionary,
    ) -> Option<TimedLabel> {
        let expression = self.plan.static_result(function)?;
        // The bound also names what a branch not taken would have read.
        let bound = labels
            .untraced(|labels| self.expression_label(expression, None, &[], labels))
            .ok()?;
        if let Some(counters) = self.derivations {
            counters
                .counts
                .borrow_mut()
                .entry(function)
                .or_default()
                .resolved += 1;
        }
        Some(bound)
    }

    pub(super) fn record_reuse(&self, source: FunctionId) {
        if let Some(counters) = self.derivations {
            counters
                .counts
                .borrow_mut()
                .entry(source)
                .or_default()
                .reused += 1;
        }
    }
}
