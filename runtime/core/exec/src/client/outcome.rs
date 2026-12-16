//! Retain the observation that governed disclosure, before the runtime
//! converts a handler return or fault to an unlabeled wire value.

use super::*;
use crate::runtime::{Run, RunFault};
use commonfabric_core_kernel::{Label, join_labels};
use commonfabric_core_store::schema::outcome::{Detail, Disposition, Reason, Shown};

fn result_label(value: &Datum, labels: &LabelDictionary) -> Option<Label> {
    let mut label = super::views::portable(labels, &value.label).ok()?;
    for child in value.children() {
        label = join_labels(&label, &result_label(child, labels)?);
    }
    Some(label)
}

impl Evaluator<'_> {
    pub fn invoke_labeled(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
        viewer: &Clearance,
    ) -> (Result<(Run, Disposition), Disposition>, Option<Label>) {
        let initial = self.allocations.map(|a| {
            let counters = a.0.take();
            a.0.set(counters.clone());
            counters
        });
        let mut outcome = self.invoke(handler, args.clone(), ingress, labels, budget, viewer);
        let label = match &mut outcome {
            Ok((
                run,
                Disposition::Committed {
                    result: shown @ Shown::Value(_),
                    ..
                },
            )) => {
                let label = run
                    .result
                    .as_ref()
                    .ok()
                    .and_then(|v| result_label(v, labels));
                if label.is_none() {
                    *shown = Shown::Withheld;
                }
                label
            }
            Err(Disposition::Refused { reason })
                if matches!(
                    reason.detail(),
                    Some(Detail::Handler(_) | Detail::Limit { .. })
                ) =>
            {
                // The invocation API discards failed traces. Recover the fault
                // from the same immutable snapshot and fuel limit. No staged
                // effects from this trace are admitted or committed.
                let counters = self
                    .allocations
                    .zip(initial)
                    .map(|(a, start)| (a, a.0.replace(start)));
                let trace = self.trace_handler(handler, args, ingress, labels, budget);
                if let Some((a, end)) = counters {
                    a.0.set(end);
                }
                let label = trace.ok().and_then(|run| {
                    let error = run.result.err()?;
                    if labels.can_access_id(viewer, &run.branch_label) != Ok(true)
                        || labels.can_access_id(viewer, &error.label) != Ok(true)
                    {
                        return None;
                    }
                    let detail = match error.fault {
                        RunFault::FailedAssertion(text) => Detail::Handler(text.to_utf16()),
                        _ => {
                            let (limit, value) = run.bound?;
                            Detail::Limit { limit, value }
                        }
                    };
                    if reason.detail() != Some(&detail) {
                        return None;
                    }
                    super::views::portable(labels, &error.label).ok()
                });
                if label.is_none() {
                    *reason = Reason::new(reason.class());
                }
                label
            }
            _ => None,
        };
        (outcome, label)
    }
}
