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

/// Why the browser did not compute the last press of a page.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unpredicted {
    /// The server draws the part of the page that has the control.
    Part,
    /// The page did not get the rows behind all inputs of the handler.
    Inputs,
    /// The press calls a verb of an instance.
    Verb,
    /// The handler does something that only the server does.
    Server,
    /// The page has not got every row and label that the handler needs.
    Rows,
}

/// What the page shows where a gesture took place.
pub(super) struct Place<'a> {
    pub template: TemplateId,
    pub row: Option<&'a OutputRow>,

    /// The row that a person dropped, from any part of the page (CLIENT-143).
    pub dropped: &'a PlanTable<Text, Datum>,
}

impl Evaluator<'_> {
    /// Computes an argument from the row at the time of the gesture.
    pub fn event_capture(
        &self,
        function: FunctionId,
        template: TemplateId,
        row: Option<&OutputRow>,
        labels: &mut LabelDictionary,
        observed: &mut Observations,
    ) -> Result<Datum, Refusal> {
        let plan = self.plan().executable();
        let mut args = vec![];
        if !plan.functions[function.0 as usize]
            .body
            .parameters
            .is_empty()
        {
            let row = row.ok_or(Refusal::Missing)?;
            let view = plan.templates[&template].view;
            // Display columns can hold a released address or no address in
            // place of the declared type. The verifier forbids reading them
            // from a capture. Keep their labels and mark them unavailable in
            // the argument only, so all other columns still get type checked.
            let fields = row.fields()?;
            let mut converted = None;
            for (&id, value) in fields {
                if matches!(*value.value, Value::Opaque(_) | Value::Undefined)
                    && views::display_column(plan, view, id)
                {
                    let record = converted.get_or_insert_with(|| fields.clone());
                    record.insert(
                        id,
                        Datum::new(Value::Reason(UnavailableReason::Error), value.label.clone()),
                    );
                }
            }
            args.push(match converted {
                Some(record) => Datum::new(Value::Record(record), row.record.label.clone()),
                None => row.record.clone(),
            });
        }
        let run = self.capture_function(function, args, labels, BUDGET)?;
        crate::cfc::event_admitted(&run, self.session.clearance(), labels)?;
        observed.extend_reads(run.observations);
        run.result.map_err(|_| Refusal::Refused)
    }
}

/// Resolves one event record in binding order, preserving capture reads.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn arguments(
    browser: &BrowserSession,
    gesture: &Gesture,
    binding: &EventBinding,
    Place {
        row,
        dropped,
        template,
    }: Place,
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
                evaluator.event_capture(*function, template, row, labels, observed)?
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

/// Rows named by the control, its arguments and what the handler read.
pub(super) fn named(
    read: &Observations,
    owner: Option<Id>,
    args: &[Datum],
    target: &Target,
) -> PlanSet<Id> {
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
    ids
}

pub(super) fn dependencies(
    pending: &[Candidate<'_>],
    read: &Observations,
    ids: &PlanSet<Id>,
) -> (Vec<Vec<u8>>, PlanTable<Id, AllocationCause>) {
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

/// Whether the page lacks something that the run reads, or that the views in
/// `computed` read in its changes. A tombstone records a known removal. A window
/// can otherwise show the handle of a row without supplying the row to this
/// recipient.
pub(super) fn missing(
    run: &crate::runtime::Run,
    plan: &ExecutablePlan,
    computed: &PlanKeys<ViewId>,
    world: &World,
) -> bool {
    let changes = run.changes.iter().map(|edit| &edit.change);
    lookups::lacks_field(changes, plan, computed, world)
        || run.observations.missing_input
        || run.observations.rows.iter().any(|key| {
            !world.rows.contains_key(key)
                && !world.tombstones.contains_key(key)
                && !run.observations.allocations.contains_key(&key.id)
        })
}

/// A shifted loop can no longer supply a provisional row to the next press.
pub(super) enum Replayed {
    Applied(crate::runtime::Run),
    Shifted(crate::runtime::Run),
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
    ) -> Option<Replayed> {
        if self.withdrawn || self.dependencies.iter().any(|id| failed.contains(id)) {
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
        evaluator.from_view = true;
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
        // Filter both runs even on the first replay after a new local edit.
        run.changes
            .retain(|edit| !self.superseded(edit, replay.local, replay.through));
        if missing(&run, replay.plan.executable(), replay.computed, &stated) {
            failed.insert(self.id.clone());
            return None;
        }
        if self.shifted(&run, replay.local, replay.through) {
            failed.insert(self.id.clone());
            return Some(Replayed::Shifted(run));
        }
        // A later entry can already have made an event. Its stored changes
        // still count for prediction, but the press preceded its tab edits.
        if self.ordinal > replay.through {
            run.changes
                .retain(|edit| !edit.is_session(replay.plan.executable()));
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
        // The next press can itself read principalOf. Preserve the
        // original writes for settlement and replay only unattested values.
        let mut visible = run.changes.clone();
        for edit in &mut visible {
            if unconfirmed(&mut edit.change, labels).is_err() {
                failed.insert(self.id.clone());
                return None;
            }
        }
        crate::runtime::apply_rows(world, &visible, replay.session.partition());
        if let Some(changes) = revisions {
            for (key, _, after) in changes {
                *after = world.rows.get(key).cloned();
            }
        }
        Some(Replayed::Applied(run))
    }

    pub(super) fn record(&mut self, plan: &ExecutablePlan, replay: Option<Replayed>) {
        if self.withdrawn {
            return;
        }
        let run = match replay {
            Some(Replayed::Applied(run)) => Some(run),
            Some(Replayed::Shifted(run)) => {
                self.varied
                    .get_or_insert_with(PlanSet::new)
                    .extend(matching::created_ids(plan, &self.edits));
                self.edits = run.changes;
                self.withdrawn = true;
                self.handler = None;
                self.confirmed_mixed = None;
                self.allocations.clear();
                return;
            }
            None => None,
        };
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
            if self.allocations.values().any(|made| made.place.is_none()) {
                self.handler = None;
            }
            self.edits.clear();
            self.allocations.clear();
        }
    }
}

/// Compares stored values independently of the evidence on the server's copy.
fn same_values(a: &crate::Row, b: &crate::Row) -> bool {
    a.fields.len() == b.fields.len()
        && a.fields.iter().all(|(field, value)| {
            b.fields
                .get(field)
                .is_some_and(|v| value.value.same_key(&v.value))
        })
}

/// Final values of the rows a run created and did not remove again.
fn creations<'a>(
    edits: impl IntoIterator<Item = &'a Staged>,
) -> PlanMap<Id, (RelationId, crate::Row)> {
    let mut rows = PlanMap::new();
    for edit in edits {
        match &edit.change {
            RowChange::Create(key, row) => {
                rows.insert(key.id, (key.relation, row.clone()));
            }
            RowChange::Set(key, field, value) => {
                if let Some((_, row)) = rows.get_mut(&key.id) {
                    row.fields.insert(*field, value.clone());
                }
            }
            RowChange::Remove(key) => {
                rows.remove(&key.id);
            }
            _ => {}
        }
    }
    rows
}

impl Pending {
    fn superseded(&self, edit: &Staged, local: &[SessionOverlay], through: u64) -> bool {
        local.iter().any(|state| {
            state.ordinal > self.ordinal
                && state.ordinal <= through
                && state.reaches(self)
                && state.replaces(edit)
        })
    }

    /// Replaying a loop reuses its provisional ordinals. A different set
    /// of creations must never take over the elements of the previous run.
    fn shifted(&self, run: &crate::runtime::Run, local: &[SessionOverlay], through: u64) -> bool {
        if !self.allocations.values().any(|made| made.place.is_none()) {
            return false;
        }
        let before = creations(
            self.edits
                .iter()
                .filter(|edit| !self.superseded(edit, local, through)),
        );
        let after = creations(&run.changes);
        before.len() != after.len()
            || before.iter().any(|(id, (relation, row))| {
                !after
                    .get(id)
                    .is_some_and(|(next, value)| next == relation && same_values(row, value))
            })
    }

    /// Keeps a site's elements only when each ordinal names the same, unique
    /// value on both sides. A new first pass of a loop can shift every ordinal.
    pub(super) fn retain_elements(
        &self,
        confirmed: &image::Decoded,
        mapped: &PlanMap<(SiteId, u64), Id>,
        retained: &mut PlanSet<Id>,
    ) {
        if self.allocations.is_empty() || mapped.is_empty() {
            return;
        }
        let rows = creations(&self.edits);
        let mut sites = PlanMap::<SiteId, Vec<_>>::new();
        for (&id, made) in &self.allocations {
            sites.entry(made.site).or_default().push((id, made.ordinal));
        }
        let mut counts = PlanMap::<SiteId, usize>::new();
        for &(site, _) in mapped.keys() {
            *counts.entry(site).or_default() += 1;
        }
        for (site, group) in sites {
            if counts.get(&site) != Some(&group.len()) {
                continue;
            }
            let mut seen = Vec::new();
            if group.iter().all(|&(id, ordinal)| {
                let (Some(&(relation, ref row)), Some(&new)) =
                    (rows.get(&id), mapped.get(&(site, ordinal)))
                else {
                    return false;
                };
                if !confirmed
                    .row(&RowKey { relation, id: new })
                    .is_some_and(|other| same_values(row, other))
                    || seen.iter().any(|&other| same_values(row, other))
                {
                    return false;
                }
                seen.push(row);
                true
            }) {
                retained.extend(group.into_iter().map(|(id, _)| id));
            }
        }
    }
}

/// Selects the current predictions after replay. A later edit of this tab
/// takes precedence even if the earlier event has yet to settle.
pub(super) fn visible_edits(
    plan: &ExecutablePlan,
    request: &BrowserSubscription,
    pending: &[Pending],
    replayed: &PlanMap<u64, Vec<Staged>>,
    local: &[SessionOverlay],
    labels: &mut LabelDictionary,
) -> Result<Vec<Staged>, Refusal> {
    let mut edits = Vec::new();
    for event in pending.iter().filter(|event| same_target(request, event)) {
        if event.withdrawn {
            continue;
        }
        let current = replayed.get(&event.ordinal).unwrap_or(&event.edits);
        for edit in current {
            let presence = matches!(&edit.change, RowChange::Set(key, field, _)
                if plan.relations[&key.relation].fields[field].storage == StorageClass::Presence);
            if !(event.predict || presence) || event.superseded(edit, local, u64::MAX) {
                continue;
            }
            let mut edit = edit.clone();
            unconfirmed(&mut edit.change, labels)?;
            edits.push(edit);
        }
    }
    Ok(edits)
}

/// A local copy can carry a label from a confirmed source. It cannot
/// attest who authored the new value, even when the source was signed.
fn unconfirmed(change: &mut RowChange, labels: &mut LabelDictionary) -> Result<(), Refusal> {
    let strip = |value: &mut Datum, labels: &mut LabelDictionary| {
        visit_value(value, &mut |part| {
            let inputs = labels.observed(&part.label).map_err(|_| Refusal::Refused)?;
            part.label = labels.computed(&inputs);
            Ok(())
        })
    };
    match change {
        RowChange::Create(_, row) => {
            let inputs = labels
                .observed(&row.existence)
                .map_err(|_| Refusal::Refused)?;
            row.existence = labels.computed(&inputs);
            for value in row.fields.values_mut() {
                strip(value, labels)?;
            }
        }
        RowChange::Set(_, _, value) => strip(value, labels)?,
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{IntegrityAtom, Label, PrincipalClaim};

    #[test]
    fn principal_of_waits_for_confirmation_even_on_copied_fields() {
        let mut labels = LabelDictionary::default();
        let public = labels.public();
        let reader = BrowserSession {
            id: vec![1],
            principal: "reader".into(),
        };
        let (session, _) = BrowserPolicy::default()
            .session(&reader, 0, &labels)
            .unwrap();
        let signed = labels
            .intern(Label {
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "writer".into(),
                    message_id: None,
                }],
                ..Default::default()
            })
            .unwrap();
        let author = |labels: &mut LabelDictionary, label: &TimedLabel| {
            labels
                .principal_of(
                    session.clearance(),
                    [label],
                    &public,
                    PrincipalClaim::AuthoredBy,
                )
                .unwrap()
                .0
        };
        let key = RowKey {
            relation: RelationId(0),
            id: Id::from_bytes([1; 32]),
        };
        let inner = Datum::new(Value::Int(1), signed.clone());
        let field = Datum::new(Value::Array(vec![inner]), signed.clone());
        let row = crate::Row {
            existence: signed.clone(),
            fields: [(FieldId(0), field.clone())].into(),
        };
        for mut change in [
            RowChange::Create(key.clone(), row),
            RowChange::Set(key, FieldId(0), field),
        ] {
            unconfirmed(&mut change, &mut labels).unwrap();
            let value = match &change {
                RowChange::Create(_, row) => {
                    assert_eq!(author(&mut labels, &row.existence), None);
                    &row.fields[&FieldId(0)]
                }
                RowChange::Set(_, _, value) => value,
                _ => unreachable!(),
            };
            assert_eq!(author(&mut labels, &value.label), None);
            assert_eq!(
                author(&mut labels, &value.children().next().unwrap().label),
                None
            );
            assert_eq!(author(&mut labels, &signed).as_deref(), Some("writer"));
        }
    }
}
