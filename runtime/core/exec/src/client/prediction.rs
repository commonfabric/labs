//! Tracks the writes observed by a gesture and resolves mounted references.

use super::*;
use crate::{Reference, RowKey, eval::OutputRow, runtime::Observations};
use commonfabric_core_ir::identity::Id;

/// Identifies a row allocated by an earlier gesture in this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllocationCause {
    pub event: Vec<u8>,
    pub site: SiteId,
    pub ordinal: u64,
}

/// A destination resolved by a verified binding at the mounted row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Handler(HandlerId, Vec<Datum>),
    Verb(Id),
    Field(RowKey, FieldId),
}

pub(super) fn captured(
    binding: &Binding,
    row: Option<&OutputRow>,
    evaluator: &Evaluator,
    labels: &mut LabelDictionary,
    observed: &mut Observations,
) -> Result<Datum, Refusal> {
    let mounted = || row.ok_or(Refusal::Refused);
    let value = match binding {
        Binding::Column { field } => {
            let mounted = mounted()?;
            let value = mounted.field(*field)?.clone();
            if let Some(key) = evaluator.world.rows.keys().find(|key| key.id == mounted.id) {
                observed.fields.insert((key.clone(), *field), value.clone());
            }
            value
        }
        Binding::FieldRef { row: column, field } => {
            let owner = mounted()?.field(*column)?;
            let Value::Reference(Reference::Row(key)) = &*owner.value else {
                return Err(Refusal::Refused);
            };
            Datum::new(
                Value::Reference(Reference::Field {
                    row: key.clone(),
                    field: *field,
                    writable: true,
                }),
                owner.label.clone(),
            )
        }
        Binding::Constant { constant } => evaluator.constant(*constant, labels)?,
        Binding::Compute { function } => {
            let run =
                evaluator.function(*function, vec![mounted()?.record.clone()], labels, BUDGET)?;
            crate::cfc::event_admitted(&run, evaluator.session.clearance(), labels)?;
            run.result.map_err(|_| Refusal::Refused)?
        }
        Binding::Input { input } => evaluator.constant(
            evaluator.plan().inputs[input]
                .default
                .ok_or(Refusal::Refused)?,
            labels,
        )?,
        _ => return Err(Refusal::Refused),
    };
    if !crate::cfc::readable(&value, evaluator.session.clearance(), labels)
        .map_err(|_| Refusal::Refused)?
    {
        return Err(Refusal::Refused);
    }
    Ok(value)
}

pub(super) fn resolve(
    target: &EventBindingTarget,
    row: Option<&OutputRow>,
    evaluator: &Evaluator,
    labels: &mut LabelDictionary,
    observed: &mut Observations,
) -> Result<Target, Refusal> {
    let mut read = |binding: &Binding| captured(binding, row, evaluator, labels, observed);
    match target {
        EventBindingTarget::Handler { handler } => {
            let mut values = Vec::new();
            for input in evaluator.plan().handlers[handler].state.values() {
                values.push(read(&Binding::Input { input: *input })?);
            }
            Ok(Target::Handler(*handler, values))
        }
        EventBindingTarget::VerbRef {
            reference: Binding::Verb { handler, state },
        } => Ok(Target::Handler(
            *handler,
            state.values().map(read).collect::<Result<_, _>>()?,
        )),
        EventBindingTarget::VerbRef { reference } => match &*read(reference)?.value {
            Value::Reference(Reference::Handle(id)) => Ok(Target::Verb(*id)),
            _ => Err(Refusal::Refused),
        },
        EventBindingTarget::FieldRef { reference } => match &*read(reference)?.value {
            Value::Reference(Reference::Field {
                row,
                field,
                writable: true,
            }) => Ok(Target::Field(row.clone(), *field)),
            _ => Err(Refusal::Refused),
        },
    }
}

fn references(value: &Datum, ids: &mut BTreeSet<Id>) {
    if let Value::Reference(Reference::Handle(id)) = &*value.value {
        ids.insert(*id);
    }
    if let Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) = &*value.value {
        ids.insert(row.id);
    }
    for child in value.children() {
        references(child, ids);
    }
}

pub(super) fn dependencies(
    pending: &[Pending],
    request: &BrowserSubscription,
    read: &Observations,
    owner: Option<Id>,
    args: &[Datum],
    target: &Target,
) -> (Vec<Vec<u8>>, BTreeMap<Id, AllocationCause>) {
    let mut ids = BTreeSet::new();
    ids.extend(owner);
    match target {
        Target::Field(key, _) => {
            ids.insert(key.id);
        }
        Target::Verb(id) => {
            ids.insert(*id);
        }
        _ => {}
    }
    for arg in args {
        references(arg, &mut ids);
    }
    for ((key, _), value) in &read.fields {
        ids.insert(key.id);
        references(value, &mut ids);
    }
    let mut dependencies = Vec::new();
    let mut causes = BTreeMap::new();
    let mut fields = BTreeSet::new();
    for event in pending.iter().rev().filter(|p| same_target(request, p)) {
        let mut depends = false;
        for (id, (site, ordinal)) in &event.allocations {
            if ids.contains(id) {
                depends = true;
                causes.insert(
                    *id,
                    AllocationCause {
                        event: event.id.clone(),
                        site: *site,
                        ordinal: *ordinal,
                    },
                );
            }
        }
        for entry in &event.edits {
            depends |= match &entry.change {
                RowChange::Set(key, field, _) => {
                    let slot = (key.clone(), *field);
                    read.fields.contains_key(&slot) && fields.insert(slot)
                }
                RowChange::Remove(key) | RowChange::Create(key, _) => {
                    read.rows.contains(key) || read.scans.contains(&key.relation)
                }
                _ => false,
            };
        }
        if depends {
            dependencies.push(event.id.clone())
        }
    }
    dependencies.reverse();
    (dependencies, causes)
}

pub(super) fn local(plan: &ExecutablePlan, entry: &Staged) -> bool {
    let key = match &entry.change {
        RowChange::Set(key, ..) | RowChange::Create(key, ..) | RowChange::Remove(key) => key,
        _ => return false,
    };
    plan.relations[&key.relation].scope == Scope::PerSession
}

impl Pending {
    /// Replays at the original event time with the current authenticated clearance.
    pub(super) fn replay(
        &self,
        plan: &crate::VerifiedPlan,
        identity: &SpaceIdentity,
        session: &Session,
        world: &mut World,
        labels: &mut LabelDictionary,
        failed: &mut BTreeSet<Vec<u8>>,
    ) -> Option<crate::runtime::Run> {
        if self.dependencies.iter().any(|id| failed.contains(id)) {
            failed.insert(self.id.clone());
            return None;
        }
        let handler = self.handler?;
        let event_session = session.at_event_time(self.time);
        let run = Evaluator::new(
            plan,
            world,
            &event_session,
            identity,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .run_handler(handler, self.args.clone(), self.ordinal, labels, BUDGET);
        let Ok(run) = run else {
            failed.insert(self.id.clone());
            return None;
        };
        apply(world, &run.changes, session.partition());
        Some(run)
    }

    pub(super) fn record(&mut self, run: Option<crate::runtime::Run>) {
        if let Some(run) = run {
            self.edits = run.changes;
            self.allocations = run.observations.allocations;
        } else {
            self.edits.clear();
            self.allocations.clear();
        }
    }
}
