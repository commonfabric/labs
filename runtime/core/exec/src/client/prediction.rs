//! Tracks the writes observed by a gesture and resolves mounted references.

use super::*;
use crate::{
    Reference, RowKey,
    eval::{EventOrigin, OutputRow},
    runtime::{Observations, RunFault},
};
use commonfabric_core_ir::{identity::Id, plan::SELECTION};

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

/// What the page shows where a gesture took place.
pub(super) struct Place<'a> {
    pub row: Option<&'a OutputRow>,

    /// The row that a person dropped, from any part of the page (CLIENT-143).
    pub dropped: &'a PlanTable<Text, Datum>,
}

/// Resolves one event record in binding order, preserving capture reads.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn arguments(
    browser: &BrowserSession,
    gesture: &Gesture,
    binding: &EventBinding,
    Place { row, dropped }: Place,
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
                let value = Value::Reference(reference.clone());
                let value = match row {
                    _ if gesture.event_type.index_key() == b"cf-drop" => dropped.get(name).cloned(),
                    Some(mounted) if matches!(reference, Reference::Row(key) if Some(key) == owner) => {
                        Some(Datum::new(value, mounted.record.label.clone()))
                    }
                    Some(mounted) => {
                        let mut fields = mounted.fields()?.values();
                        fields.find(|field| *field.value == value).cloned()
                    }
                    None => None,
                };
                let value = value.ok_or(Refusal::Refused)?;
                if !crate::cfc::readable(&value, evaluator.session.clearance(), labels)
                    .map_err(|_| Refusal::Refused)?
                {
                    return Err(Refusal::Refused);
                }
                let label = value.label.clone();
                in_detail(plan, input, value, label)
            }
            EventArgument::Payload { name }
                if name.index_key() == b"detail"
                    && gesture.event_type.index_key() == b"cf-selection-change" =>
            {
                selection(plan, input, gesture, &supplier(labels)?)?
            }
            EventArgument::Payload { name } => {
                let value = match gesture.payload.get(name) {
                    Some(value) => value,
                    // A press with the keyboard has no place, for example.
                    None if input.optional => continue,
                    None => return Err(Refusal::Refused),
                };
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
                if matches!(plan.types[input.ty.0 as usize], TypeDef::Principal) {
                    let Value::Text(did) = &*datum.value else {
                        return Err(Refusal::Refused);
                    };
                    let text = String::from_utf16(&did.to_utf16()).map_err(|_| Refusal::Refused)?;
                    commonfabric_core_identity::parse_mldsa65_did(&text)
                        .map_err(|_| Refusal::Refused)?;
                    wrap(Value::Principal(did.clone()))
                } else {
                    in_detail(plan, input, datum, supplied)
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
        if matches!(
            binding.target,
            EventBindingTarget::Handler { .. }
                | EventBindingTarget::Reviewed { .. }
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

/// A record with one field carries the value of a component event in `detail`.
fn in_detail(plan: &ExecutablePlan, input: &FieldType, value: Datum, label: TimedLabel) -> Datum {
    match &plan.types[input.ty.0 as usize] {
        TypeDef::Record { fields }
            if fields.len() == 1 && !matches!(*value.value, Value::Record(_)) =>
        {
            let field = *fields.keys().next().unwrap();
            Datum::new(Value::Record(PlanTable::from([(field, value)])), label)
        }
        _ => value,
    }
}

/// The browser sends the four values of a selection. A handler that takes the
/// event's whole `detail` gets them as one record.
fn selection(
    plan: &ExecutablePlan,
    input: &FieldType,
    gesture: &Gesture,
    label: &TimedLabel,
) -> Result<Datum, Refusal> {
    let TypeDef::Record { fields } = &plan.types[input.ty.0 as usize] else {
        return Err(Refusal::Refused);
    };
    if fields.len() != SELECTION.len() {
        return Err(Refusal::Refused);
    }
    let mut record = PlanTable::new();
    for (&field, name) in fields.keys().zip(SELECTION) {
        let Some(GesturePayload::Literal(value)) = gesture.payload.get(&name.into()) else {
            return Err(Refusal::Refused);
        };
        record.insert(field, crate::eval::constant_datum(value, label));
    }
    Ok(Datum::new(Value::Record(record), label.clone()))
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

/// Reports a handler's message or the limit it reached when the person
/// may read what made the handler fail.
pub(super) fn refusal(
    run: &crate::runtime::Run,
    session: &Session,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<Change, Refusal> {
    let Err(fault) = &run.result else {
        return Err(Refusal::Refused);
    };
    let work = run.bound.map(|_| &run.fuel_label);
    for label in [&run.branch_label, &fault.label].into_iter().chain(work) {
        for clearance in [session.clearance(), display] {
            if labels.can_access_id(clearance, label) != Ok(true) {
                return Err(crate::cfc::Cause::Clearance.refused());
            }
        }
    }
    if let Some((bound, value)) = run.bound {
        let message = format!("The handler reached the {} limit ({value}).", bound.name());
        return Ok(Change::Threw {
            text: message.as_str().into(),
        });
    }
    let RunFault::FailedAssertion(text) = &fault.fault else {
        return Err(Refusal::Refused);
    };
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

/// Puts what the handler found in the fields of the tab in place of what the run
/// left there, because the server runs the handler again from these values. A
/// found value that names a row which the page does not have stays out. Another
/// person may have removed that row, and the server would refuse the event.
pub(super) fn restore_found(
    observed: &mut Observations,
    evaluator: &Evaluator,
    labels: &mut LabelDictionary,
) {
    let (plan, world) = (evaluator.plan.executable(), evaluator.world);
    for ((row, field), value) in observed.fields.iter_mut() {
        if plan.relations[&row.relation].scope != Scope::PerSession {
            continue;
        }
        let Some(fields) = world.rows.get(row).map(|row| &row.fields) else {
            continue;
        };
        let found = match (
            fields.get(field),
            world.field_labels.get(&(row.relation, *field)),
        ) {
            (Some(found), _) => found.clone(),
            (None, Some(label)) => Datum::new(Value::Undefined, label.clone()),
            (None, None) => continue,
        };
        if evaluator.may_name(&found, labels) {
            *value = found;
        }
    }
}

pub(super) fn dependencies(
    pending: &[Candidate<'_>],
    read: &Observations,
    owner: Option<Id>,
    args: &[Datum],
    target: &Target,
) -> (Vec<Vec<u8>>, PlanTable<Id, AllocationCause>) {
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
    dependencies.reverse();
    (dependencies, causes)
}

impl Pending {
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
        let stated = tab_lists::as_stated(world, &self.lists, &event_session, labels);
        let mut evaluator = Evaluator::new(
            replay.plan,
            &stated,
            &event_session,
            replay.identity,
            &bindings,
            &authority,
        );
        evaluator.origin = EventOrigin::Session;
        // Replay the session inputs the server received, even after another edit.
        // The lists are in `stated`.
        evaluator.session_inputs = Some(&self.session_values);
        let Ok(mut run) = evaluator.run_handler(
            handler,
            self.args.clone(),
            self.ordinal,
            labels,
            HANDLER_BASE_FUEL,
        ) else {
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

    pub(super) fn record(&mut self, plan: &ExecutablePlan, run: Option<crate::runtime::Run>) {
        let varied = match &run {
            Some(run) => !matching::same_rows(plan, &self.edits, &run.changes),
            None => matching::creates(plan, &self.edits),
        };
        if varied {
            self.varied
                .get_or_insert_with(PlanSet::new)
                .extend(matching::created_ids(plan, &self.edits));
        }
        if let Some(run) = run {
            self.edits = run.changes;
            self.allocations = run.observations.allocations;
        } else {
            self.edits.clear();
            self.allocations.clear();
        }
    }
}
