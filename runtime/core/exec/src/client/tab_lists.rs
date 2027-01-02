//! The lists of a tab that an event takes to the server (CLIENT-53).
//!
//! The server holds no row of session scope. A handler that reads such a list
//! finds there the rows that its event states, in the order of the list.

use super::*;
use crate::{
    Reference, Row, RowKey,
    runtime::{Destination, Observations, Run},
};

/// A row of a list, with the fields that the handler reads.
#[derive(Clone, Debug, PartialEq)]
pub struct TabRow {
    pub id: Id,
    pub fields: PlanTable<FieldId, Datum>,
}

/// The rows of each list in their order. A list without rows is stated too.
pub type TabLists = PlanTable<RelationId, Vec<TabRow>>;

/// Whether one of the lists has a row with this identifier.
pub fn has_row(lists: &TabLists, id: &[u8]) -> bool {
    (lists.values().flatten()).any(|row| row.id.as_bytes() == id)
}

/// The values of a tab that an event takes to the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabValues {
    /// The fields that the tab has once.
    pub fields: SessionFields,
    pub lists: TabLists,
    /// The lists of other instances, which a handler of the event can call.
    pub called: PlanTable<[u8; 32], CalledLists>,
    /// The fields that called verbs wrote in each instance. They can hold data that
    /// the space stores.
    pub given: PlanTable<[u8; 32], PlanSet<FieldUse>>,
    /// The earlier events whose answers the browser lacked, in their order.
    pub after: Vec<Unanswered>,
}

/// An earlier event of the tab that can still change values which this one
/// states. It names each such field and list of the instances that this one calls.
/// A value that the tab has set itself since then is not among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unanswered {
    pub event: Vec<u8>,
    pub fields: PlanSet<(RowKey, FieldId)>,
    pub lists: PlanSet<([u8; 32], RelationId)>,
}

/// The fields of a list, each of which a verb that changes the list can write.
pub fn given_list(
    plan: &ExecutablePlan,
    relation: RelationId,
) -> impl Iterator<Item = FieldUse> + '_ {
    let fields = plan.relations.get(&relation).into_iter();
    fields.flat_map(move |def| {
        let fields = def.fields.keys();
        fields.map(move |&field| FieldUse { relation, field })
    })
}

impl TabValues {
    /// The values of the fields and of the rows.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn iter(&self) -> impl Iterator<Item = (FieldUse, &Datum)> {
        let slot = |relation, field| FieldUse { relation, field };
        let fields = self.fields.iter();
        let fields = fields.map(move |((row, field), value)| (slot(row.relation, *field), value));
        let listed = self.lists.iter().flat_map(move |(&relation, rows)| {
            let values = rows.iter().flat_map(|row| row.fields.iter());
            values.map(move |(&field, value)| (slot(relation, field), value))
        });
        fields.chain(listed)
    }

    /// As `iter`, to change the values.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (FieldUse, &mut Datum)> {
        let slot = |relation, field| FieldUse { relation, field };
        let fields = self.fields.iter_mut();
        let fields = fields.map(move |((row, field), value)| (slot(row.relation, *field), value));
        let listed = self.lists.iter_mut().flat_map(move |(&relation, rows)| {
            let values = rows.iter_mut().flat_map(|row| row.fields.iter_mut());
            values.map(move |(&field, value)| (slot(relation, field), value))
        });
        fields.chain(listed)
    }

    /// The rows in the lists of other instances.
    pub fn called_rows(&self) -> impl Iterator<Item = &TabRow> {
        let lists = self.called.values().flat_map(PlanTable::values);
        lists.flatten().flatten()
    }

    /// The values of other instances as if a handler had read them, or nothing if
    /// there are none.
    pub(super) fn named(&self) -> Option<Observations> {
        let mut read = Observations {
            fields: self.fields.clone(),
            ..Default::default()
        };
        for lists in self.called.values() {
            for (&relation, rows) in lists {
                for row in rows.iter().flatten() {
                    let key = RowKey {
                        relation,
                        id: row.id,
                    };
                    for (&field, value) in &row.fields {
                        read.fields.insert((key.clone(), field), value.clone());
                    }
                }
            }
        }
        (!read.fields.is_empty()).then_some(read)
    }

    /// Whether `edits` of an event of `instance` add, remove or move rows of a
    /// list that this states. An empty list has no row that could tell.
    pub(super) fn lists_changed(&self, instance: &[u8], edits: &[Staged]) -> bool {
        let lists = <[u8; 32]>::try_from(instance);
        let lists = lists.ok().and_then(|id| self.called.get(&id));
        lists.is_some_and(|lists| {
            edits.iter().any(|entry| match &entry.change {
                RowChange::Create(row, _)
                | RowChange::Remove(row)
                | RowChange::MoveAfter(row, _) => {
                    lists.get(&row.relation).is_some_and(Option::is_some)
                }
                _ => false,
            })
        })
    }

    /// Puts in the values that an earlier event left in the instances that this one
    /// calls, as a browser states them that has its answer `results`. `sender` is the
    /// instance of that event, and `own` the one of these values. `plans` has the
    /// plans of the results. It also states what those verbs wrote, which a new
    /// session of the tab does not know.
    ///
    /// Fails if the result does not say what the browser would state. The values
    /// can then be a mix of old and new ones.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn answer(
        &mut self,
        named: &Unanswered,
        results: &[SessionResult],
        (sender, own): ([u8; 32], [u8; 32]),
        partition: u32,
        plans: &PlanTable<PlanHash, &ExecutablePlan>,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        for result in results {
            let changes = &result.changes;
            let instance = result.called.unwrap_or(sender);
            if !changes.given.is_empty() {
                let given = self.given.entry(instance).or_default();
                given.extend(changes.given.iter().cloned());
            }
            if instance == own {
                continue;
            }
            let at = |slot: &FieldUse| {
                let row = session_key(instance, slot.relation, partition);
                (row, slot.field)
            };
            let kept = changes.kept.iter().map(|(slot, _)| at(slot));
            let kept: Vec<_> = kept.filter(|at| named.fields.contains(at)).collect();
            let mut fields = changes.fields.iter().flatten();
            let fields = fields.any(|(slot, _)| named.fields.contains(&at(slot)));
            let lists = changes.lists.iter().flatten();
            let lists: Vec<_> = lists
                .filter(|(id, _)| named.lists.contains(&(instance, *id)))
                .collect();
            if kept.is_empty() && !fields && lists.is_empty() {
                continue;
            }
            let plan = *plans.get(&result.plan).ok_or(Refusal::Missing)?;
            // The browser keeps a value of its own run that the result withholds.
            // It has made no run of a verb.
            let lacking = Datum::new(Value::Reason(UnavailableReason::Refused), labels.public());
            self.fields
                .extend(kept.into_iter().map(|at| (at, lacking.clone())));
            let left = result.restore(
                plan,
                (instance, partition),
                &Default::default(),
                &[],
                labels,
            )?;
            for entry in &left {
                let RowChange::Set(row, field, value) = &entry.change else {
                    continue;
                };
                let at = (row.clone(), *field);
                if !named.fields.contains(&at) {
                    continue;
                }
                let mut stated = value.clone();
                if value.has_failure() {
                    stated = lacking.clone();
                } else {
                    let ty = &plan.relations[&row.relation].fields[field].ty;
                    field_payload(plan, ty, &mut stated, labels)?;
                }
                self.fields.insert(at, stated);
            }
            for (id, list) in lists {
                let known = self.called.entry(instance).or_default();
                let before = known.entry(*id).or_insert_with(|| Some(vec![]));
                // A row also keeps no older value than one that the result withholds.
                *before = match before.take() {
                    Some(rows) if list.stated() => changed_list(plan, *id, rows, &left, labels)?,
                    _ => None,
                };
            }
        }
        Ok(())
    }

    /// Leaves out the values that `named` can have changed, after `answer` failed.
    /// Their fields and lists stay named.
    pub(super) fn forget(&mut self, named: &Unanswered, labels: &LabelDictionary) {
        let lacking = Value::Reason(UnavailableReason::Refused);
        let lacking = Datum::new(lacking, labels.public());
        for at in &named.fields {
            self.fields.insert(at.clone(), lacking.clone());
        }
        for &(instance, relation) in &named.lists {
            let lists = self.called.entry(instance).or_default();
            lists.insert(relation, None);
        }
    }
}

/// The rows of a list of another instance after the changes `left`, or nothing
/// if a value may not go to the server.
fn changed_list(
    plan: &ExecutablePlan,
    relation: RelationId,
    before: Vec<TabRow>,
    left: &[crate::runtime::Staged],
    labels: &mut LabelDictionary,
) -> Result<Option<Vec<TabRow>>, Refusal> {
    let public = labels.public();
    let mut changes = Vec::new();
    for row in &before {
        let made = Row {
            existence: public.clone(),
            fields: row.fields.clone(),
        };
        let id = row.id;
        let made = RowChange::Create(RowKey { relation, id }, made);
        changes.push(session::restored(
            &public,
            Destination::Membership(relation),
            made,
        ));
    }
    let mut set = PlanSet::new();
    for entry in left {
        match &entry.change {
            RowChange::Set(row, field, _) if row.relation == relation => {
                set.insert((row.id, *field));
            }
            RowChange::Create(row, _) | RowChange::MoveAfter(row, _) | RowChange::Remove(row)
                if row.relation == relation => {}
            _ => continue,
        }
        changes.push(entry.clone());
    }
    // A run also names a list that it left empty.
    if changes.is_empty() {
        return Ok(Some(before));
    }
    let mut rows = of_called(plan, &changes, labels)?
        .remove(&relation)
        .flatten();
    // The event already had these values in the form of a message.
    for row in rows.iter_mut().flatten() {
        let Some(before) = before.iter().find(|before| before.id == row.id) else {
            continue;
        };
        for (field, value) in &before.fields {
            if !set.contains(&(row.id, *field)) {
                row.fields.insert(*field, value.clone());
            }
        }
    }
    Ok(rows)
}

/// The lists of an instance that the tab has changed. The browser names a list
/// without its rows if it may not send them.
pub type CalledLists = PlanTable<RelationId, Option<Vec<TabRow>>>;

/// Whether `relation` is a list of the tab, and not the row of its own fields.
pub(super) fn is_list(plan: &ExecutablePlan, policy: &BrowserPolicy, relation: RelationId) -> bool {
    plan.relations.get(&relation).is_some_and(|def| {
        def.scope == Scope::PerSession
            && !def.presence()
            && !policy.inputs.values().any(|own| own.relation == relation)
    })
}

/// Whether the query reads a list of the tab.
pub(super) fn reads_list(plan: &ExecutablePlan, policy: &BrowserPolicy, query: &QueryDef) -> bool {
    query.inputs.iter().any(|input| {
        matches!(input, ViewInput::Relation { relation } if is_list(plan, policy, *relation))
    })
}

/// Puts the expressions that read a list of the tab over the server's result,
/// which was computed without the rows. An expression that also needs a stored
/// value which the page does not hold keeps the server's result.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn show(
    evaluator: &Evaluator,
    policy: &BrowserPolicy,
    parameters: &[Datum],
    outputs: &mut views::Delivered,
    labels: &mut LabelDictionary,
) {
    let plan = evaluator.plan().executable();
    let mut worlds: Option<[World; 2]> = None;
    for ((id, window), output) in outputs.iter_mut() {
        let query = &plan.queries[id];
        // A result that failed on the server stays as it is.
        let Ok(output) = output else { continue };
        let [shown] = &mut output.rows[..] else {
            continue;
        };
        if *window != 0 || !reads_list(plan, policy, query) {
            continue;
        }
        // What fails in the second world, and not in the first, needs a list.
        let worlds = worlds.get_or_insert_with(|| {
            [true, false].map(|lists| {
                let mut world = evaluator.world.clone();
                let held = |relation: RelationId| {
                    lists && is_list(plan, policy, relation)
                        || policy.inputs.values().any(|own| own.relation == relation)
                };
                world.existence.retain(|&relation, _| held(relation));
                world.field_labels.retain(|key, _| held(key.0));
                world
            })
        });
        let arguments = if query.takes_arguments() {
            parameters
        } else {
            &[]
        };
        let run = |world, labels: &mut LabelDictionary| {
            Evaluator {
                partial: true,
                ..Evaluator::new(
                    evaluator.plan(),
                    world,
                    evaluator.session,
                    evaluator.identity,
                    evaluator.bindings,
                    evaluator.writer_authority,
                )
            }
            .as_view()
            .query(*id, arguments, labels, BUDGET, &mut Default::default())
            .ok()
            .filter(|output| output.rows.len() == 1)
        };
        let [with, without] = &*worlds;
        let Some(with) = run(with, labels) else {
            continue;
        };
        let without = run(without, labels);
        let own = &with.rows[0].record;
        let (Value::Record(fields), Value::Record(own_fields)) =
            (&*shown.record.value, &*own.value)
        else {
            continue;
        };
        // What the query read outside a field restricts its readers too.
        let Ok(around) = labels.join_ids(&with.existence, &own.label) else {
            continue;
        };
        let mut fields = fields.clone();
        for (field, value) in own_fields {
            let lacks = without.as_ref().is_none_or(|output| {
                (output.rows[0].field(FieldId(*field))).map_or(true, Datum::has_failure)
            });
            if lacks
                && !value.has_failure()
                && let Ok(label) = labels.join_ids(&value.label, &around)
            {
                fields.insert(*field, Datum::new((*value.value).clone(), label));
            }
        }
        shown.record = Datum::new(Value::Record(fields), shown.record.label.clone());
    }
}

/// Adds the relations of the rows that `value` names.
fn relations(value: &Datum, named: &mut Vec<RelationId>) {
    if let Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) = &*value.value {
        named.push(row.relation);
    }
    for child in value.children() {
        relations(child, named);
    }
}

/// Collects the lists that a handler can read, and the lists of the rows that
/// its `arguments` or the tab's fields in `observed` name. The fields of their
/// rows leave `declared`, and the reads of them join `observed`.
///
/// The message has no labels. A list with a value that is not public therefore
/// stays in the browser, and the server refuses a handler that reads it.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn collect<'a>(
    evaluator: &Evaluator,
    policy: &BrowserPolicy,
    handler: Option<HandlerId>,
    arguments: impl Iterator<Item = &'a Datum>,
    declared: &mut PlanKeys<FieldUse>,
    observed: &mut Observations,
    labels: &mut LabelDictionary,
) -> TabLists {
    let plan = evaluator.plan().executable();
    let mut fields = Vec::new();
    declared.retain(|field| {
        let own = !is_list(plan, policy, field.relation);
        if !own {
            fields.push(field.clone());
        }
        own
    });
    let mut pending: Vec<_> = fields.iter().map(|field| field.relation).collect();
    if let Some(def) = handler.and_then(|id| plan.handlers.get(&id)) {
        pending.extend(&def.effects.reads.relations);
    }
    arguments.for_each(|value| relations(value, &mut pending));
    for value in observed.fields.values() {
        relations(value, &mut pending);
    }
    let mut lists = TabLists::new();
    let mut seen = PlanSet::new();
    while let Some(relation) = pending.pop() {
        if !is_list(plan, policy, relation) || !seen.insert(relation) {
            continue;
        }
        let read = fields.iter().filter(|used| used.relation == relation);
        let Some(rows) = public_rows(evaluator, relation, read, labels) else {
            continue;
        };
        observed.scans.insert(relation);
        let mut stated = Vec::with_capacity(rows.len());
        for (key, fields) in rows {
            for (&field, value) in &fields {
                relations(value, &mut pending);
                observed.fields.insert((key.clone(), field), value.clone());
            }
            stated.push(TabRow { id: key.id, fields });
        }
        lists.insert(relation, stated);
    }
    lists
}

/// The rows that `changes` of this tab left in the lists of an instance, for the
/// verbs that can read them. A list starts empty in each tab. A list with a value
/// that is not public has no rows here, as in `collect`.
pub(super) fn of_called(
    plan: &ExecutablePlan,
    changes: &[crate::runtime::Staged],
    labels: &mut LabelDictionary,
) -> Result<CalledLists, Refusal> {
    let mut lists = CalledLists::new();
    let mut world = World::default();
    crate::runtime::apply_rows(&mut world, changes, &[]);
    let mut verbs = Vec::new();
    for verb in plan.interface.verbs.values() {
        verbs.push(&plan.handlers[&verb.handler].effects.reads);
    }
    let mut public = PlanTable::new();
    for entry in changes {
        let (RowChange::Set(key, ..)
        | RowChange::Create(key, _)
        | RowChange::MoveAfter(key, _)
        | RowChange::Remove(key)) = &entry.change
        else {
            continue;
        };
        *public.entry(key.relation).or_insert(true) &= labels.is_public(&entry.label);
    }
    for (relation, public) in public {
        let Some(def) = plan.relations.get(&relation) else {
            continue;
        };
        if def.scope != Scope::PerSession || def.presence() {
            continue;
        }
        let read = |field| session::verbs_read(plan, &FieldUse { relation, field });
        let fields: Vec<_> = def.fields.keys().copied().filter(|&id| read(id)).collect();
        if fields.is_empty()
            && !verbs
                .iter()
                .any(|reads| reads.relations.contains(&relation))
        {
            continue;
        }
        let mut rows = public.then(Vec::new);
        for key in world.ordered_keys(relation) {
            let Some(known) = &mut rows else { break };
            let row = world.rows.get(&key).expect("a listed row");
            let mut stated = PlanTable::new();
            let mut fits = labels.is_public(&row.existence);
            for &id in &fields {
                // An optional field can be absent.
                let Some(value) = row.fields.get(&id) else {
                    continue;
                };
                let mut value = value.clone();
                fits &= !value.has_failure()
                    && views::joined(&value, labels)?.confidentiality.is_empty();
                field_payload(plan, &def.fields[&id].ty, &mut value, labels)?;
                stated.insert(id, value);
            }
            if !fits {
                rows = None;
                break;
            }
            known.push(TabRow {
                id: key.id,
                fields: stated,
            });
        }
        lists.insert(relation, rows);
    }
    Ok(lists)
}

/// As `event_payload`, for the fields of rows.
pub(super) fn payload(
    plan: &ExecutablePlan,
    world: &World,
    mut lists: TabLists,
    labels: &mut LabelDictionary,
) -> Result<TabLists, Refusal> {
    for (relation, rows) in lists.iter_mut() {
        for row in rows {
            let key = RowKey {
                relation: *relation,
                id: row.id,
            };
            for (field, value) in row.fields.iter_mut() {
                world.restore_reference(&key, *field, value);
                let ty = &plan.relations[relation].fields[field].ty;
                field_payload(plan, ty, value, labels)?;
            }
        }
    }
    Ok(lists)
}

type PublicRow = (RowKey, PlanTable<FieldId, Datum>);

/// Reads `fields` of every row of a list, or nothing if one is not public.
fn public_rows<'a>(
    evaluator: &Evaluator,
    relation: RelationId,
    fields: impl Iterator<Item = &'a FieldUse> + Clone,
    labels: &mut LabelDictionary,
) -> Option<Vec<PublicRow>> {
    let world = evaluator.world;
    // Everybody may know how many rows there are, also if there are none.
    let membership = crate::cfc::membership(world, relation, labels).ok()?;
    if !labels.is_public(&membership) {
        return None;
    }
    let mut rows = Vec::new();
    for key in world.ordered_keys(relation) {
        if !evaluator.in_scope(&key) {
            continue;
        }
        evaluator.public_session_row(&key, labels)?;
        let order = world.row_order.get(&key);
        if order.is_some_and(|(_, label)| !labels.is_public(label)) {
            return None;
        }
        let mut read = PlanTable::new();
        for used in fields.clone() {
            let value = evaluator.public_session_input(&key, used.field, labels)?;
            read.insert(used.field, value);
        }
        rows.push((key, read));
    }
    Some(rows)
}

/// Whether each list is one that a tab can have, with values of the fields that
/// the handler declares.
pub fn valid_lists(
    plan: &ExecutablePlan,
    handler: &HandlerDef,
    policy: &BrowserPolicy,
    lists: &TabLists,
) -> bool {
    let declared = session_reads(plan, handler, policy);
    lists.iter().all(|(&relation, rows)| {
        let mut ids = PlanSet::new();
        is_list(plan, policy, relation)
            && rows.iter().all(|row| {
                ids.insert(row.id)
                    && row.fields.iter().all(|(&field, value)| {
                        declared.contains(&FieldUse { relation, field })
                            && valid_input(
                                plan,
                                &plan.relations[&relation].fields[&field].ty,
                                value,
                            )
                    })
            })
    })
}

/// Whether a list that an event brings for a called instance is a list of a tab
/// there, with values that its fields can have.
pub fn fits_called(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    relation: RelationId,
    rows: Option<&[TabRow]>,
) -> bool {
    let mut ids = PlanSet::new();
    is_list(plan, policy, relation)
        && rows.iter().copied().flatten().all(|row| {
            let fields = &plan.relations[&relation].fields;
            let mut stated = row.fields.iter();
            ids.insert(row.id)
                && stated.all(|(field, value)| {
                    let def = fields.get(field);
                    def.is_some_and(|def| valid_input(plan, &def.ty, value))
                })
        })
}

/// Whether the person may name every row that the stated rows refer to, or the
/// event knows that the person does not find it. The stated rows themselves have
/// to be in the evaluator's world.
#[cfg(not(target_arch = "wasm32"))]
pub fn may_name(evaluator: &Evaluator, lists: &TabLists, labels: &mut LabelDictionary) -> bool {
    let rows = lists.values().flatten();
    rows.flat_map(|row| row.fields.values())
        .all(|value| evaluator.finds(value, evaluator.gone, labels))
}

/// Whether the run of a handler on the server knew every field and list of the
/// tab that it read. If the server drew the instance inside a page, it holds
/// the fields itself, and `drawn` says so.
pub fn knew_reads(plan: &ExecutablePlan, run: &Run, values: &TabValues, drawn: bool) -> bool {
    let of_tab = |id: &RelationId| plan.relations[id].scope == Scope::PerSession;
    let stated: PlanTable<_, _> = (values.lists.iter())
        .flat_map(|(&relation, rows)| rows.iter().map(move |row| ((relation, row.id), row)))
        .collect();
    let reads = &run.observations;
    let known = |(row, field): &(RowKey, FieldId)| {
        values.fields.contains_key(&(row.clone(), *field))
            || reads.allocations.contains_key(&row.id)
            || (stated.get(&(row.relation, row.id)))
                .is_some_and(|row| row.fields.contains_key(field))
    };
    let listed = |id: &RelationId| plan.relations[id].presence() || values.lists.contains_key(id);
    let ranges = reads.ranges.iter().map(|range| &range.relation);
    (reads.fields.keys()).all(|read| drawn || !of_tab(&read.0.relation) || known(read))
        && (reads.scans.iter().chain(ranges)).all(|id| !of_tab(id) || listed(id))
}

/// Whether a run writes a reference to a row of the tab where the tab does not
/// keep it.
pub fn leaves_row(plan: &ExecutablePlan, run: &Run) -> bool {
    let names_row = |value: &Datum| {
        let mut named = Vec::new();
        relations(value, &mut named);
        named
            .iter()
            .any(|id| (plan.relations.get(id)).is_some_and(|of| of.scope == Scope::PerSession))
    };
    let mut kept = run.changes.iter().filter(|entry| !entry.is_session(plan));
    kept.any(|entry| match &entry.change {
        RowChange::Create(_, row) => row.fields.values().any(names_row),
        change => change.clone().payloads().any(|value| names_row(value)),
    })
}

/// The browser can keep the result of its run when the server's answer was
/// lost (CLIENT-144) only if it knew the inputs. The server uses its own clock
/// and the identity of the space for random draws and new instances.
pub(super) fn knows_result(
    plan: &ExecutablePlan,
    handler: HandlerId,
    run: &Run,
    world: &World,
) -> bool {
    let effects = &plan.handlers[&handler].effects;
    run.result.is_ok()
        && !run.observations.time
        && effects.creates_instances.is_empty()
        && !effects.context.contains(&ContextValue::Random)
        && !effects.context.contains(&ContextValue::SessionKey)
        && !reads_space(plan, run, world)
        && !gets_looked_up(plan, handler, world)
}

/// Whether a run in the browser read a value of another instance. That value can
/// be out of date.
pub(super) fn reads_elsewhere(
    plan: &ExecutablePlan,
    handler: HandlerId,
    run: &Run,
    world: &World,
) -> bool {
    !run.observations.members.is_empty() || gets_looked_up(plan, handler, world)
}

/// Whether an input of the handler is a value that the page looked up. Such a
/// value leaves no read behind.
fn gets_looked_up(plan: &ExecutablePlan, handler: HandlerId, world: &World) -> bool {
    let mut inputs = plan.handlers[&handler].state.values();
    inputs.any(|id| !world.inputs.contains_key(id) && world.looked_up.contains_key(id))
}

/// Whether a run in the browser read something that the space stores. `world`
/// has empty rows for the stored fields that the handler can write.
pub(super) fn reads_space(plan: &ExecutablePlan, run: &Run, world: &World) -> bool {
    let reads = &run.observations;
    let of_space = |id: &RelationId| plan.relations[id].scope != Scope::PerSession;
    let found = |row: &RowKey| of_space(&row.relation) && !reads.allocations.contains_key(&row.id);
    let own = |row: &RowKey| world.inputs.values().any(|(own, _)| own == row);
    let ranges = reads.ranges.iter().map(|range| &range.relation);
    reads.fields.keys().any(|(row, _)| found(row))
        || reads.rows.iter().any(|row| found(row) && !own(row))
        || reads.scans.iter().chain(ranges).any(of_space)
        || !reads.members.is_empty()
        || reads.people
}

/// Returns `world` with the lists that a pending event stated, whatever the tab
/// has done to them since.
pub(super) fn as_stated<'a>(
    world: &'a World,
    lists: &TabLists,
    session: &Session,
    labels: &LabelDictionary,
) -> std::borrow::Cow<'a, World> {
    let mut world = std::borrow::Cow::Borrowed(world);
    if !lists.is_empty() {
        state_lists(world.to_mut(), lists, session, &labels.public());
    }
    world
}

/// Gives `world` the stated lists in the place of those that it has. A row that
/// it already had keeps the fields that are not stated.
pub fn state_lists(world: &mut World, lists: &TabLists, session: &Session, label: &TimedLabel) {
    for (&relation, rows) in lists {
        let mut known = PlanTable::new();
        for key in world.ordered_keys(relation) {
            world.row_order.remove(&key);
            if let Some(row) = world.rows.remove(&key) {
                known.insert(key.id, row.fields);
            }
        }
        for (position, row) in rows.iter().enumerate() {
            let key = RowKey {
                relation,
                id: row.id,
            };
            let order = (position as u64, label.clone());
            world.row_order.insert(key.clone(), order);
            world
                .partitions
                .insert(key.clone(), session.partition().to_vec());
            let mut fields = known.remove(&row.id).unwrap_or_default();
            fields.extend(row.fields.clone());
            let row = Row {
                existence: label.clone(),
                fields,
            };
            world.rows.insert(key, row);
        }
    }
}

/// Gives the rows that `state_lists` put into `world` the values that they have
/// after `settle_tab_values`.
#[cfg(not(target_arch = "wasm32"))]
pub fn restate_lists(world: &mut World, lists: &TabLists) {
    for (&relation, rows) in lists {
        for row in rows {
            let id = row.id;
            if let Some(stated) = world.rows.get_mut(&RowKey { relation, id }) {
                stated.fields.extend(row.fields.clone());
            }
        }
    }
}
