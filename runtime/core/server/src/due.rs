//! What an evaluation of a trigger query does to the events that are sent at a
//! time (VIEW-71). The server and `cf test` share these decisions.

use commonfabric_core_exec::{Datum, Value, client::encode_field};
use commonfabric_core_ir::plan::{ExecutablePlan, HandlerId, TypeDef};
use commonfabric_core_store::binding::DueEvent;
use sha2::{Digest, Sha256};

use crate::HostResult;

/// What happens to an event that an evaluation returned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Send it now, as the person whose commit is evaluated.
    Send,
    /// Send it now, as the person that the recorded time names.
    SendAsRecorded,
    /// Record its time, with the person whose commit is evaluated.
    Record,
    /// Leave the recorded time as it is.
    Keep,
}

/// Decides at `now` for an event with the time `at` and the given digest.
pub fn step(now: i64, at: Option<i64>, digest: [u8; 32], recorded: Option<&DueEvent>) -> Step {
    let Some(at) = at else { return Step::Send };
    match recorded.filter(|due| due.digest == digest) {
        Some(due) if !due.armed => Step::Keep,
        Some(_) if at <= now => Step::SendAsRecorded,
        Some(_) => Step::Keep,
        None if at <= now => Step::Send,
        None => Step::Record,
    }
}

/// Returns the recorded events that an evaluation shows to be withdrawn.
/// `returned` says whether it returned the event. `visible` says whether it
/// would have returned an event that is still there. A query leaves out the
/// rows that its reader may not see and those that fail, and in the user scope
/// it returns the events of one person.
pub fn withdrawn(
    recorded: &[DueEvent],
    returned: impl Fn(&DueEvent) -> bool,
    visible: impl Fn(&DueEvent) -> bool,
) -> impl Iterator<Item = &DueEvent> {
    recorded
        .iter()
        .filter(move |due| !returned(due) && visible(due))
}

/// Identifies an event for `handler` and its time. A reference counts as the
/// row it names and not as what that row holds (LANG-145).
pub fn digest(
    plan: &ExecutablePlan,
    handler: HandlerId,
    at: i64,
    event: &Datum,
) -> HostResult<[u8; 32]> {
    let ty = plan.handlers[&handler].argument_row_type;
    let (TypeDef::Row { fields }, Value::Record(values)) =
        (&plan.types[ty.0 as usize], &*event.value)
    else {
        return Err("Invalid event for a time".into());
    };
    let mut hash = Sha256::new();
    hash.update(at.to_be_bytes());
    for (id, field) in fields {
        let value = values
            .get(&id.0)
            .filter(|v| !matches!(*v.value, Value::Undefined));
        let value = value
            .map(|value| encode_field(plan, field.ty, value))
            .transpose()
            .map_err(|refusal| format!("Invalid field in an event for a time: {refusal:?}"))?;
        hash.update(rmp_serde::to_vec(&(id.0, value))?);
    }
    Ok(hash.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_store::events::EventTarget;

    const NOW: i64 = 1_000;

    fn due(marker: u8, digest: u8, armed: bool) -> DueEvent {
        DueEvent {
            target: EventTarget {
                instance: [1; 32],
                handler: 2,
                owning_row: Some([marker; 32]),
            },
            owner: None,
            rule: 3,
            at: NOW + 1,
            digest: [digest; 32],
            class: 0,
            writer: vec![],
            armed,
        }
    }

    #[test]
    fn a_recorded_time_keeps_its_person_until_the_event_or_the_time_changes() {
        let recorded = due(1, 1, true);
        let same = |now| step(now, Some(NOW), [1; 32], Some(&recorded));
        assert_eq!(same(NOW - 1), Step::Keep);
        assert_eq!(same(NOW), Step::SendAsRecorded);
        let changed = |now| step(now, Some(NOW), [2; 32], Some(&recorded));
        assert_eq!(changed(NOW - 1), Step::Record);
        assert_eq!(changed(NOW), Step::Send);
    }

    #[test]
    fn an_event_without_a_recorded_time_waits_only_for_a_later_one() {
        assert_eq!(step(NOW, None, [1; 32], None), Step::Send);
        assert_eq!(step(NOW, Some(NOW), [1; 32], None), Step::Send);
        assert_eq!(step(NOW, Some(NOW + 1), [1; 32], None), Step::Record);
    }

    #[test]
    fn a_refused_event_is_sent_only_after_a_change() {
        let recorded = due(1, 1, false);
        let at = |digest| step(NOW, Some(NOW), [digest; 32], Some(&recorded));
        assert_eq!(at(1), Step::Keep);
        assert_eq!(at(2), Step::Send);
    }

    #[test]
    fn an_event_that_the_reader_could_not_see_is_not_withdrawn() {
        let recorded = [due(1, 1, true), due(2, 1, true), due(3, 1, true)];
        let marker = |due: &DueEvent| due.target.owning_row.unwrap()[0];
        let gone: Vec<_> = withdrawn(&recorded, |d| marker(d) == 1, |d| marker(d) != 3)
            .map(marker)
            .collect();
        assert_eq!(gone, [2]);
    }
}
