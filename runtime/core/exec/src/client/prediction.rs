//! Tracks the writes observed by a gesture and resolves mounted references.

use super::*;
use crate::{
    Reference, RowKey,
    eval::{EventOrigin, OutputRow},
    runtime::{Observations, RunFault},
};
use commonfabric_core_ir::identity::Id;

pub use commonfabric_core_store::schema::projection::{AllocationCause, Creation};

/// A destination resolved by a verified binding at the mounted row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Updates ephemeral view parameters without invoking a handler.
    Refresh,
    Handler(HandlerId, Vec<Datum>),
    Verb(Id),
    Field(RowKey, FieldId),
}

/// Resolves one event record in binding order, preserving capture reads.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn arguments(
    browser: &BrowserSession,
    gesture: &Gesture,
    binding: &EventBinding,
    row: Option<&OutputRow>,
    evaluator: &Evaluator,
    labels: &mut LabelDictionary,
    observed: &mut Observations,
) -> Result<PlanTable<u32, Datum>, Refusal> {
    let mut fields = PlanTable::new();
    // RULING-PENDING(LABEL-92) A guest supplies its choice of row just as
    // it supplies a literal. Neither inherits witnesses from the projection.
    let mut supplied: Option<TimedLabel> = None;
    let mut supplier = |labels: &mut LabelDictionary| -> Result<TimedLabel, Refusal> {
        if let Some(label) = &supplied {
            return Ok(label.clone());
        }
        let label = labels
            .intern(supplied_label(browser.principal.clone()))
            .map_err(|_| Refusal::Refused)?;
        supplied = Some(label.clone());
        Ok(label)
    };
    let owner = row.and_then(|row| evaluator.world.rows.keys().find(|key| key.id == row.id));
    let plan = evaluator.plan().executable();
    let TypeDef::Row { fields: inputs } = &plan.types[binding.argument_row_type.0 as usize] else {
        return Err(Refusal::Refused);
    };
    for (&field, argument) in &binding.arguments {
        let input = inputs.get(&field).ok_or(Refusal::Refused)?;
        let mut value = match argument {
            EventArgument::Column { field } => captured(
                &Binding::Column { field: *field },
                row,
                evaluator,
                labels,
                observed,
            )?,
            EventArgument::Constant { value } => evaluator.constant(*value, labels)?,
            EventArgument::GuestRow { name, collection } => {
                let Some(Reference::Row(key)) = gesture.handles.get(name) else {
                    return Err(Refusal::Refused);
                };
                let mounted = row.ok_or(Refusal::Refused)?;
                let column = mounted.field(*collection)?;
                let Value::Array(items) = &*column.value else {
                    return Err(Refusal::Refused);
                };
                // Every delivery to this frame passes the public property sink.
                // Check the full collection, including fields after the chosen row.
                let observed = commonfabric_core_kernel::join_labels(
                    &views::portable(labels, &mounted.record.label)?,
                    &views::joined(column, labels)?,
                );
                if !commonfabric_core_kernel::trusted::Guest::can_write(
                    &observed, &Default::default(), false,
                ) || !items.iter().any(|item| {
                    matches!(&*item.value, Value::Record(record)
                        if record.get(&0).is_some_and(|reference|
                            matches!(&*reference.value, Value::Reference(Reference::Row(row)) if row == key)))
                }) {
                    return Err(Refusal::Refused);
                }
                Datum::new(
                    Value::Reference(Reference::Row(key.clone())),
                    supplier(labels)?,
                )
            }
            EventArgument::Handle { name } => {
                let reference = gesture.handles.get(name).ok_or(Refusal::Refused)?;
                let mounted = row.ok_or(Refusal::Refused)?;
                let value = Value::Reference(reference.clone());
                if matches!(reference, Reference::Row(key) if Some(key) == owner) {
                    Datum::new(value, mounted.record.label.clone())
                } else {
                    mounted
                        .fields()?
                        .values()
                        .find(|field| *field.value == value)
                        .ok_or(Refusal::Refused)?
                        .clone()
                }
            }
            EventArgument::Payload { name } => {
                let value = gesture.payload.get(name).ok_or(Refusal::Refused)?;
                let supplied = supplier(labels)?;
                let label = &supplied;
                let wrap = |v| Datum::new(v, label.clone());
                let datum = match value {
                    GesturePayload::Literal(v) => crate::eval::constant_datum(v, label),
                    GesturePayload::Files(files) => wrap(Value::Array(
                        files
                            .iter()
                            .map(|(file, code, name)| {
                                wrap(Value::Record(PlanTable::from([
                                    (
                                        0,
                                        wrap(Value::Upload(Box::new((file.clone(), code.clone())))),
                                    ),
                                    (1, wrap(Value::Text(name.clone()))),
                                ])))
                            })
                            .collect(),
                    )),
                };
                // A single-field record carries the scalar from a component event.
                if matches!(plan.types[input.ty.0 as usize], TypeDef::Principal) {
                    let Value::Text(did) = &*datum.value else {
                        return Err(Refusal::Refused);
                    };
                    let text = String::from_utf16(&did.to_utf16()).map_err(|_| Refusal::Refused)?;
                    commonfabric_core_identity::parse_mldsa65_did(&text)
                        .map_err(|_| Refusal::Refused)?;
                    wrap(Value::Principal(did.clone()))
                } else if let TypeDef::Record { fields } = &plan.types[input.ty.0 as usize]
                    && fields.len() == 1
                    && !matches!(*datum.value, Value::Record(_))
                {
                    wrap(Value::Record(PlanTable::from([(
                        *fields.keys().next().unwrap(),
                        datum,
                    )])))
                } else {
                    datum
                }
            }
            EventArgument::Compute { function } => {
                let args = if evaluator.plan().executable().functions[function.0 as usize]
                    .body
                    .parameters
                    .is_empty()
                {
                    Vec::new()
                } else {
                    vec![row.ok_or(Refusal::Missing)?.record.clone()]
                };
                let run = evaluator.capture_function(*function, args, labels, BUDGET)?;
                crate::cfc::event_admitted(&run, evaluator.session.clearance(), labels)?;
                observed.extend_reads(run.observations);
                run.result.map_err(|_| Refusal::Refused)?
            }
        };
        // The verifier admits an optional expression for a sparse field.
        // CLIENT-67 gives reviewed captures to the server to reconstruct.
        if matches!(
            binding.target,
            EventBindingTarget::Handler { .. }
                | EventBindingTarget::VerbRef {
                    reference: Binding::Verb { .. }
                }
        ) && matches!(
            argument,
            EventArgument::Column { .. }
                | EventArgument::Compute { .. }
                | EventArgument::Constant { .. }
        ) {
            field_payload(plan, input, &mut value, labels)?;
        }
        // An event with an unavailable argument is refused (VIEW-84).
        if value.reason().is_some() {
            return Err(Refusal::Refused);
        }
        fields.insert(field.0, value);
    }
    Ok(fields)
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
            let row = mounted()?.record.clone();
            let run = evaluator.capture_function(*function, vec![row], labels, BUDGET)?;
            crate::cfc::event_admitted(&run, evaluator.session.clearance(), labels)?;
            observed.extend_reads(run.observations);
            run.result.map_err(|_| Refusal::Refused)?
        }
        Binding::Input { input } => evaluator.input(*input, labels)?,
        _ => return Err(Refusal::Refused),
    };
    if value.reason().is_some()
        || !crate::cfc::readable(&value, evaluator.session.clearance(), labels)
            .map_err(|_| Refusal::Refused)?
    {
        return Err(Refusal::Refused);
    }
    Ok(value)
}

/// Whether a run stopped at a row that this browser does not hold.
pub(super) fn lacks_row(run: &crate::runtime::Run) -> bool {
    matches!(&run.result, Err(fault) if fault.fault == RunFault::MissingRow)
}

/// The message of a handler that refused its gesture with a `throw` or a
/// refused library call, which the server reports in the same way. The person
/// may read it only if they may read what made the handler fail.
pub(super) fn thrown(
    run: &crate::runtime::Run,
    session: &Session,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<Change, Refusal> {
    let Err(fault) = &run.result else {
        return Err(Refusal::Refused);
    };
    let RunFault::FailedAssertion(text) = &fault.fault else {
        return Err(Refusal::Refused);
    };
    for label in [&run.branch_label, &fault.label] {
        for clearance in [session.clearance(), display] {
            if labels.can_access_id(clearance, label) != Ok(true) {
                return Err(crate::cfc::Cause::Clearance.refused());
            }
        }
    }
    Ok(Change::Threw { text: text.clone() })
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
        EventBindingTarget::Handler { handler } | EventBindingTarget::Reviewed { handler, .. } => {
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
            crate::try_map(state.values(), read)?,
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

fn references(value: &Datum, ids: &mut PlanSet<Id>) {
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

/// Only successful replays contribute writes or provisional identities.
pub(super) type Revisions = Vec<(RowKey, Option<crate::Row>, Option<crate::Row>)>;

pub(super) struct Candidate<'a> {
    pub id: &'a [u8],
    pub revisions: Revisions,
    pub edits: Vec<Staged>,
    pub allocations: PlanTable<Id, Creation>,
}

/// What a gesture needs of the events before it.
pub(super) struct Dependencies {
    pub events: Vec<Vec<u8>>,
    /// The cause of each new row that the gesture names.
    pub causes: PlanTable<Id, AllocationCause>,
}

/// Returns nothing if the gesture names a row that the page did not expect.
pub(super) fn dependencies(
    pending: &[Candidate<'_>],
    expected: Origins,
    read: &Observations,
    owner: Option<Id>,
    args: &[Datum],
    target: &Target,
) -> Option<Dependencies> {
    let mut ids = PlanSet::new();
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
    if ids.iter().any(|id| expected.other.contains(id)) {
        return None;
    }
    let mut dependencies = Vec::new();
    let mut causes = PlanTable::new();
    let mut fields = PlanSet::new();
    for event in pending.iter().rev() {
        let mut depends = event.revisions.iter().any(|(key, before, after)| {
            read.ranges
                .iter()
                .any(|range| range.conflicts(key, before.as_ref(), after.as_ref()))
        });
        for (id, creation) in &event.allocations {
            if ids.contains(id) {
                depends = true;
                causes.insert(
                    *id,
                    AllocationCause {
                        event: event.id.to_vec(),
                        creation: *creation,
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
                RowChange::MoveAfter(key, _)
                | RowChange::Remove(key)
                | RowChange::Create(key, _) => {
                    read.rows.contains(key) || read.scans.contains(&key.relation)
                }
                _ => false,
            };
        }
        if depends {
            dependencies.push(event.id.to_vec())
        }
    }
    for (id, cause) in expected.causes {
        if ids.contains(&id) {
            if !dependencies.contains(&cause.event) {
                dependencies.push(cause.event.clone());
            }
            causes.insert(id, cause);
        }
    }
    dependencies.reverse();
    Some(Dependencies {
        events: dependencies,
        causes,
    })
}

/// What the page expected of an event, until the prediction changed or the server
/// answered. A gesture that a person made by then names a new row by its cause in
/// this prediction. Only the server knows whether it created that row in the same
/// place (CLIENT-46).
pub(super) struct Expected {
    pub event: Vec<u8>,
    /// The last page on which a person can have made such a gesture.
    pub page: u32,
    pub made: PlanTable<Id, Creation>,
    /// The rows that the event creates by now, or that its answer lists.
    pub rows: PlanTable<(SiteId, u64), Id>,
}

/// The new rows that a gesture on an earlier page can name.
#[derive(Default)]
pub(super) struct Origins {
    /// Each identifier on that page, with the one by which the core knows the
    /// row now.
    pub names: Vec<(Id, Id)>,
    causes: PlanTable<Id, AllocationCause>,
    /// Rows of the same events that the page did not expect.
    other: PlanSet<Id>,
}

impl Origins {
    pub(super) fn new(expected: &[Expected], page: u32) -> Self {
        let mut origins = Self::default();
        let expected = &expected[..0];
        let mut seen = PlanSet::new();
        for was in expected {
            // The first one that is left is what this page expected.
            if was.page < page || !seen.insert(&was.event) {
                continue;
            }
            let mut rows = was.rows.clone();
            for (&id, made) in &was.made {
                let now = rows.remove(&(made.site, made.ordinal)).unwrap_or(id);
                origins.names.push((id, now));
                let cause = AllocationCause {
                    event: was.event.clone(),
                    creation: *made,
                };
                origins.causes.insert(now, cause);
            }
            origins.other.extend(rows.into_values());
        }
        origins
    }
}

impl Pending {
    /// The rows that the server is expected to create. No answer lists a row that
    /// only this tab holds.
    pub(super) fn expected(&self, plan: &ExecutablePlan) -> PlanTable<Id, Creation> {
        let mut made = self.allocations.clone();
        for edit in self.edits.iter().filter(|edit| edit.is_session(plan)) {
            if let RowChange::Create(key, _) = &edit.change {
                made.remove(&key.id);
            }
        }
        made
    }

    /// Replays at the original event time with the current authenticated clearance.
    pub(super) fn replay(
        &self,
        replay: &Replay,
        world: &mut World,
        labels: &mut LabelDictionary,
        mut revisions: Option<&mut Revisions>,
        failed: &mut PlanSet<Vec<u8>>,
    ) -> Option<crate::runtime::Run> {
        if self.dependencies.iter().any(|id| failed.contains(id)) {
            failed.insert(self.id.clone());
            return None;
        }
        let handler = self.handler?;
        let event_session = replay.session.at_event_time(self.time);
        let bindings = PlanTable::new();
        let authority = PlanTable::new();
        let mut evaluator = Evaluator::new(
            replay.plan,
            world,
            &event_session,
            replay.identity,
            &bindings,
            &authority,
        );
        evaluator.origin = EventOrigin::Session;
        // Replay the session inputs the server received, even after another edit.
        evaluator.session_inputs = Some(&self.session_values);
        let Ok(mut run) =
            evaluator.run_handler(handler, self.args.clone(), self.ordinal, labels, BUDGET)
        else {
            failed.insert(self.id.clone());
            return None;
        };
        for state in replay.local {
            if state.ordinal > self.ordinal
                && state.space == self.space
                && state.plan == self.plan
                && state.instance == self.instance
            {
                run.changes.retain(|edit| !state.replaces(edit));
            }
        }
        if let Some(changes) = &mut revisions {
            for entry in &run.changes {
                if let RowChange::Set(k, ..)
                | RowChange::Create(k, _)
                | RowChange::MoveAfter(k, _)
                | RowChange::Remove(k) = &entry.change
                {
                    changes.push((k.clone(), world.rows.get(k).cloned(), None));
                }
            }
        }
        crate::runtime::apply_rows(world, &run.changes, replay.session.partition());
        if let Some(changes) = revisions {
            for (key, _, after) in changes {
                *after = world.rows.get(key).cloned();
            }
        }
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
