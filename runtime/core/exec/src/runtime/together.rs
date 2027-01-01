//! The handlers that one event runs. All of them commit, or none does.

use super::{Change, Destination, Run, World, WritePolicy};
use commonfabric_core_ir::plan::{EventTarget, ExecutablePlan, HandlerId};
use commonfabric_core_kernel::{FactoredLabel, KernelFault, Label, LabelDictionary, TimedLabel};

/// What decided an event that can run several handlers.
///
/// Whoever may read what one of them stored learns that no other one failed. So each
/// change has to fit what every handler read, as [`Run::branch_label`] says it. A
/// handler cannot know what a later one will read. If that matters, the host runs the
/// event again and gives the first handler [`Together::missing`] in
/// [`crate::eval::Evaluator::together`]. The calls pass it on.
// RULING-PENDING(LABEL-132)
// SPEC-PENDING https://github.com/commonfabric/specs/pull/173
#[derive(Default)]
pub struct Together {
    decided: FactoredLabel,
    /// What decided the handler that ran last.
    last: FactoredLabel,
    /// What decided each handler that changed something, apart from its calls within
    /// the space.
    changed: Vec<FactoredLabel>,
}

impl Together {
    /// Adds a handler that did not fail. `labels` are those of the run.
    pub fn ran(&mut self, run: &Run, labels: &LabelDictionary) -> Result<(), KernelFault> {
        let decided = confidentiality(labels.resolve(&run.branch_label)?)?;
        self.decided = self.decided.join(&decided);
        let mut changes = run.changes.iter();
        if changes.any(|entry| !matches!(entry.change, Change::SendMember(..))) {
            self.changed.push(decided.clone());
        }
        self.last = decided;
        Ok(())
    }

    /// Adds a call that the last handler made into another space. That space gets the
    /// call only if no handler fails, and runs it after the event has committed.
    pub fn called_elsewhere(&mut self) {
        self.changed.push(self.last.clone());
    }

    /// What decided the event, if a handler changed something and was not checked
    /// against all of it.
    pub fn missing(
        self,
        labels: &mut LabelDictionary,
    ) -> Result<Option<FactoredLabel>, KernelFault> {
        let decided = labels.intern(self.decided.clone())?;
        for known in self.changed {
            let known = labels.intern(known)?;
            if !labels.can_write_ids(&decided, &known)? {
                return Ok(Some(self.decided));
            }
        }
        Ok(None)
    }
}

/// Lets a handler's calls take along the labels of what it read. The field that receives
/// a value decides whether it admits the label.
pub fn admit_calls(
    plan: &ExecutablePlan,
    handler: HandlerId,
    world: &mut World,
    labels: &mut LabelDictionary,
) -> Result<(), KernelFault> {
    let Some(definition) = plan.handlers.get(&handler) else {
        return Ok(());
    };
    for target in &definition.effects.sends {
        let EventTarget::Member { interface, verb } = *target else {
            continue;
        };
        // Every label is within a clause that nobody satisfies.
        let ceiling = labels.intern(Label {
            confidentiality: vec![vec![]],
            integrity: vec![],
        })?;
        let policy = WritePolicy {
            ceiling,
            integrity: None,
        };
        let call = Destination::Member(interface, verb);
        world.destinations.insert(call, policy);
    }
    Ok(())
}

/// What a called handler starts with. What its callers read decided that there is a
/// call. That the handler ran shows it, even if it does not read its argument.
pub fn caused_by(
    argument: &TimedLabel,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, KernelFault> {
    let caused = confidentiality(labels.resolve(argument)?)?;
    labels.intern(caused)
}

/// Evidence about a value says nothing about what the value decides.
fn confidentiality(label: &FactoredLabel) -> Result<FactoredLabel, KernelFault> {
    let plain = Label {
        confidentiality: label.confidentiality().to_vec(),
        integrity: vec![],
    };
    FactoredLabel::new(plain, label.exchange_units().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Datum, RowKey, Value, runtime::Staged};
    use commonfabric_core_ir::{identity::Id, plan::*};
    use commonfabric_core_kernel::{Atom, IntegrityAtom};

    fn readers(names: &[&str]) -> Label {
        let clauses = names.iter().map(|&name| vec![Atom::User(name.into())]);
        Label {
            confidentiality: clauses.collect(),
            integrity: vec![IntegrityAtom::AuthoredFor {
                principal: "ana".into(),
                delegate: "agent".into(),
            }],
        }
    }

    /// Adds a handler that read what `read` says, in a world of its own.
    fn add(together: &mut Together, read: &[&str], change: Option<Change>) {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let changes = change.map(|change| Staged {
            change,
            label: public.clone(),
            destination: Destination::Membership(RelationId(1)),
            site: InstructionSite {
                function: FunctionId(0),
                block_path: vec![],
                instruction: 0,
            },
            bound_verbs: Default::default(),
            text: None,
        });
        let run = Run {
            branch_label: labels.intern(readers(read)).unwrap(),
            result: Ok(Datum::new(Value::Bool(true), public.clone())),
            changes: changes.into_iter().collect(),
            observations: Default::default(),
            fuel_used: 1,
            fuel_label: public,
            bound: None,
        };
        together.ran(&run, &labels).unwrap();
    }

    fn write() -> Option<Change> {
        Some(Change::Remove(RowKey {
            relation: RelationId(1),
            id: Id::from_bytes([1; 32]),
        }))
    }

    fn call() -> Option<Change> {
        let unit = || Datum::new(Value::Bool(true), LabelDictionary::new().public());
        Some(Change::SendMember(
            unit(),
            InterfaceId(1),
            VerbId(1),
            unit(),
        ))
    }

    fn missing(together: Together) -> Option<FactoredLabel> {
        together.missing(&mut LabelDictionary::new()).unwrap()
    }

    #[test]
    fn a_change_is_checked_against_what_the_other_handlers_read() {
        let ana = Label {
            integrity: vec![],
            ..readers(&["ana"])
        };
        for written_first in [true, false] {
            let mut together = Together::default();
            if written_first {
                add(&mut together, &[], write());
                add(&mut together, &["ana"], None);
            } else {
                add(&mut together, &["ana"], call());
                add(&mut together, &[], write());
            }
            // Evidence about what was read stays out.
            let expected = FactoredLabel::try_from(ana.clone()).unwrap();
            assert_eq!(missing(together), Some(expected));
        }
    }

    #[test]
    fn a_call_into_another_space_shows_that_no_handler_failed() {
        for (read, rerun) in [(&[][..], true), (&["ana"], false)] {
            let mut together = Together::default();
            add(&mut together, read, call());
            together.called_elsewhere();
            add(&mut together, &["ana"], None);
            assert_eq!(missing(together).is_some(), rerun, "{read:?}");
        }
    }

    #[test]
    fn handlers_that_read_the_same_or_change_nothing_run_once() {
        let cases: [&[(&[&str], Option<Change>)]; 4] = [
            &[(&[], write()), (&[], write())],
            &[(&["ana"], write()), (&["ana"], None)],
            &[(&["ana", "ben"], write()), (&["ana"], None)],
            &[(&[], call()), (&["ana"], None)],
        ];
        for (index, runs) in cases.into_iter().enumerate() {
            let mut together = Together::default();
            for (read, change) in runs {
                add(&mut together, read, change.clone());
            }
            assert_eq!(missing(together), None, "{index}");
        }
    }
}
