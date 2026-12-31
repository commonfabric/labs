//! Fills in the tab values that a press could not have yet.
//!
//! A person can press again before the page has the answer to the first press.
//! The second event then names the first one, with the fields and lists that it
//! can still change (CLIENT-53). The first event has ended when the second one
//! gets its turn, and the server still holds what it left for the page. Both
//! ways to run an event then find the values that the page would have stated
//! with the answer, and log them for replay.

use std::collections::BTreeMap;

use commonfabric_core_abi::Core;
use commonfabric_core_exec::client::{self, SessionResult};
use commonfabric_core_kernel::{LabelDictionary, Stated};
use commonfabric_core_protocol::{MAX_SESSION_VALUES, statement::Statement};

use super::*;
use crate::{
    exec_core::{
        Retry,
        answers::{Answers, Asked},
    },
    protocol::{Disposition, EventMessage},
};

/// The values of an event that names earlier ones.
pub(in crate::directory) enum Named {
    /// The event has all its values.
    Complete,
    Filled {
        session_values: Vec<u8>,
        statement: Vec<u8>,
    },
    /// An earlier event still waits for another space.
    Waits,
    /// This server does not have what an earlier event left. The page has it, or
    /// gets it with the answer.
    Lacks,
}

impl Live {
    /// Puts in what the events named by `message` left in the tab. They count
    /// only if this session sent them, and only with what it may see.
    pub(in crate::directory) fn answer_named(
        &self,
        peer: &Peer,
        message: &EventMessage,
        answers: &Answers,
    ) -> HostResult<Named> {
        if !peer.verified.unanswered_events || message.session_values.is_empty() {
            return Ok(Named::Complete);
        }
        // What is not valid here is refused where the event runs.
        let mut labels = LabelDictionary::new();
        let Some((mut values, causes)) =
            Core::unresolved_tab_values(&message.session_values, &labels.public())
        else {
            return Ok(Named::Complete);
        };
        if values.after.is_empty() {
            return Ok(Named::Complete);
        }
        let (Some(plan), Ok(own), Some(target)) = (
            message.plan,
            <[u8; 32]>::try_from(message.instance.as_slice()),
            message.outcome_target(),
        ) else {
            return Ok(Named::Complete);
        };
        let plan = PlanHash(plan);
        let actor = peer.session.principal;
        let named = std::mem::take(&mut values.after);
        let mut statement = message.statement.clone();
        // A repeated event gets the outcome that it has, whatever it states.
        let ended = self.settled_event(peer, message, None)?
            || self.waits_for_call(peer, &target, &message.client_event_id)?;
        let mut limits = Stated::default();
        for named in named.iter().filter(|_| !ended) {
            let id = &named.event;
            let known = peer.ids.lock().unwrap();
            let known = known.predecessor(self.core.space_id(), id);
            let Some(at) = known.filter(|_| *id != message.client_event_id) else {
                return Ok(Named::Lacks);
            };
            let target = EventMessage::target_for(at.instance, at.handler, at.owning_row);
            if self.waits_for_call(peer, &target, id)? {
                return Ok(Named::Waits);
            }
            let store = self.core.store();
            let Some(mut receipt) = store.space_receipt(actor, at, id)? else {
                return Ok(Named::Lacks);
            };
            self.application.receipts.deliver_in(
                store,
                &peer.verified,
                at.instance,
                &mut receipt,
                Some(&self.application.plans),
            )?;
            // Any other outcome left nothing that this session may learn.
            let Disposition::Committed { .. } = receipt.disposition else {
                continue;
            };
            let kept = answers.find(&Asked {
                signer: peer.verified.signer().digest(),
                space: self.core.space_id(),
                event: Retry::new(actor.0, target, id),
                told: peer.verified.told(),
            });
            let Some(kept) = kept else {
                return Ok(Named::Lacks);
            };
            let results = kept.for_session(&peer.verified).results;
            let Some(assets) = self.plans_of(peer, &results, at.instance, (own, plan)) else {
                return Ok(Named::Lacks);
            };
            let plans = assets.iter();
            let plans = plans.map(|(hash, asset)| (*hash, asset.installed.verified()));
            let plans: Vec<_> = plans.collect();
            let plans = plans.iter().map(|(hash, plan)| (*hash, plan.executable()));
            let partition = crate::exec_core::partition(actor);
            let of_own = (own, partition);
            if values
                .answer(
                    named,
                    &results,
                    at.instance,
                    of_own,
                    &plans.collect(),
                    &mut labels,
                )
                .is_err()
            {
                return Ok(Named::Lacks);
            }
            for result in &results {
                let instance = result.called.unwrap_or(at.instance);
                for (slot, value) in result.changes.fields.iter().flatten() {
                    let row = client::session_key(instance, slot.relation, partition);
                    if named.fields.contains(&(row, slot.field)) {
                        for label in &value.labels {
                            limits.limit(&label.confidentiality);
                        }
                    }
                }
            }
        }
        // The page states where the values come from. This stands for those that
        // it did not have.
        if !limits.limits.is_empty() && !statement.is_empty() {
            let Ok(mut stated) = Statement::decode(&statement) else {
                return Ok(Named::Complete);
            };
            stated.provenance.fields.push(limits);
            let Ok(bytes) = stated.encode() else {
                return Ok(Named::Lacks);
            };
            if Statement::decode(&bytes).is_err() {
                return Ok(Named::Lacks);
            }
            statement = bytes;
        }
        let session_values = Core::encode_tab_values(&values, &causes);
        Ok(
            match session_values.filter(|bytes| bytes.len() <= MAX_SESSION_VALUES) {
                Some(session_values) => Named::Filled {
                    session_values,
                    statement,
                },
                None => Named::Lacks,
            },
        )
    }

    /// The plans of the results, or nothing if one is not the plan that the
    /// values of the event belong to.
    fn plans_of(
        &self,
        peer: &Peer,
        results: &[SessionResult],
        sender: [u8; 32],
        (own, plan): ([u8; 32], PlanHash),
    ) -> Option<BTreeMap<PlanHash, Arc<PlanAsset>>> {
        let plans = results.iter().map(|result| {
            let instance = result.called.unwrap_or(sender);
            let current = self.instance_plan(peer, instance, None)?;
            let of_event = instance != own || result.plan == plan;
            (current.hash == result.plan && of_event).then_some((current.hash, current.plan))
        });
        plans.collect()
    }
}
