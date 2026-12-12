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
    /// A dynamic entry can return a callee's result directly. Only follow
    /// unconditional forwarding after a successful return. A call graph edge
    /// by itself gives no evidence that an instruction ran.
    fn result_source(&self, mut id: FunctionId) -> Option<(FunctionId, &LabelExpr)> {
        loop {
            if let Some(expr) = self.plan.static_result(id) {
                return Some((id, expr));
            }
            let body = &self.plan.functions[id.0 as usize].body;
            let [
                Instruction {
                    operation: Operation::Call { function, .. },
                    result: Some(_),
                },
            ] = body.instructions.as_slice()
            else {
                return None;
            };
            if body.exit
                != (Exit::Return {
                    value: Some(ValueId(body.parameters.len() as u32)),
                })
            {
                return None;
            }
            id = *function;
        }
    }

    /// Selects a shared check only for identical full timed labels. A
    /// conservative bound can exceed the observed label. Stored labels and
    /// caller control can also add dependencies.
    pub(super) fn shared_result(
        &self,
        function: FunctionId,
        run: &Run,
        labels: &mut LabelDictionary,
    ) -> Option<FunctionId> {
        let result = run.result.as_ref().ok()?;
        let (source, expression) = self.result_source(function)?;
        let bound = self.expression_label(expression, None, &[], labels).ok()?;
        if let Some(counters) = self.derivations {
            counters
                .counts
                .borrow_mut()
                .entry(source)
                .or_default()
                .resolved += 1;
        }
        (result.label == bound && run.fuel_label == bound).then_some(source)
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
