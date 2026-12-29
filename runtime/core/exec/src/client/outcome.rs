//! Keep the dependencies of a disposition separate from those of its result.

use super::*;
use crate::runtime::Run;
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_store::schema::outcome::{Disposition, ObservationLabel, Shown};

fn value_label(value: &Datum, labels: &mut LabelDictionary) -> Option<TimedLabel> {
    let mut label = value.label.clone();
    for child in value.children() {
        let part = value_label(child, labels)?;
        label = labels.join_ids(&label, &part).ok()?;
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
    ) -> (
        Result<(Run, Disposition), Disposition>,
        Option<ObservationLabel>,
    ) {
        // Only the event is supplied by the caller. Reading a state parameter
        // contributes through the trace, not just because the slot is bound.
        let mut decision = match args.first() {
            None => Some(labels.public()),
            Some(arg) => value_label(arg, labels),
        };
        let mut outcome = self.invoke_observing(
            handler,
            args,
            ingress,
            labels,
            budget,
            viewer,
            |run, labels| {
                decision = decision.take().and_then(|mut known| {
                    if let Some(floors) = self.plan().interface.event_floors.get(&handler) {
                        for policy in floors.values() {
                            known = labels
                                .join_ids(&known, self.world.policies.get(policy)?)
                                .ok()?;
                        }
                    }
                    known = labels.join_ids(&known, &run.branch_label).ok()?;
                    if let Err(fault) = &run.result {
                        known = labels.join_ids(&known, &fault.label).ok()?;
                    }
                    Some(known)
                });
            },
        );
        let (disposition, result) = match &mut outcome {
            Ok((run, disposition)) => (disposition, run.result.as_ref().ok()),
            Err(disposition) => (disposition, None),
        };
        if matches!(disposition, Disposition::Undisclosed) {
            return (outcome, None);
        }
        let Some((decision, label)) = decision.and_then(|id| {
            if labels.can_access_id(viewer, &id) != Ok(true) {
                return None;
            }
            Some((id.clone(), super::views::portable(labels, &id).ok()?))
        }) else {
            *disposition = Disposition::Undisclosed;
            return (outcome, None);
        };
        let mut observed = ObservationLabel {
            id: 0,
            label,
            disposition: None,
        };
        if let Disposition::Committed {
            result: shown @ Shown::Value(_),
            ..
        } = disposition
        {
            let combined = result
                .and_then(|v| value_label(v, labels))
                .and_then(|value| labels.join_ids(&decision, &value).ok())
                .and_then(|id| super::views::portable(labels, &id).ok());
            match combined {
                None => *shown = Shown::Withheld,
                Some(label) if label != observed.label => {
                    observed.disposition = Some(std::mem::replace(&mut observed.label, label));
                }
                Some(_) => {}
            }
        }
        (outcome, Some(observed))
    }
}
