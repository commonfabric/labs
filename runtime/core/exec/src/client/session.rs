//! The session values that a run on the server leaves in the tab of its event.
//!
//! A browser can lack stored rows that a handler reads. A replay of the
//! handler on the browser's image could then write another value, or none
//! (CLIENT-54).

use super::*;
use crate::{
    Reference, Row, RowKey,
    runtime::{Destination, Run},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::Label;

/// Every session value that the committed run of one event wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionResult {
    pub event: Vec<u8>,
    /// The plan that declares the fields.
    pub plan: PlanHash,
    pub changes: TabChanges,
}

/// What a run changed in the tab of its event. A part is absent if the tab does
/// not learn it. The browser then keeps what its own run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabChanges {
    /// The fields that the tab has once.
    pub fields: Option<Vec<(FieldUse, views::Field)>>,
    /// Fields that the run wrote too, and whose values cannot go to the tab. The
    /// browser keeps its own ones. As for a list, only a session that may know
    /// the label learns of them, and the label is not sent.
    pub kept: Vec<(FieldUse, Label)>,
    pub lists: Option<ListChanges>,
}

/// The changes of each list that the handler can write, also of one that this
/// run left as it was.
pub type ListChanges = Vec<(RelationId, ListChange)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListChange {
    /// Who may know which rows the list has.
    pub label: Label,
    /// The changes in their order.
    pub steps: Vec<ListStep>,
    /// The tab may not learn what changed. There are no steps then, and the
    /// browser keeps what its own run did. The label is that of what decided the
    /// change. Only a session that may know it learns of the change at all, and
    /// the label itself stays on the server.
    pub withheld: Option<Label>,
}

/// One change of a list.
#[derive(Clone, Debug, PartialEq)]
pub enum ListStep {
    Put {
        id: [u8; 32],
        place: ListPlace,
        /// The values that change. A new row has all of its values here.
        fields: Vec<(FieldId, ListValue)>,
    },
    Remove {
        id: [u8; 32],
    },
}

/// What a step says of a value.
#[derive(Clone, Debug, PartialEq)]
pub enum ListValue {
    Stated(views::Field),
    /// The row has a value here that a later event could not restore the label
    /// of. The browser keeps its own one. As for a list, only a session that may
    /// know the label learns that there is a value, and the label is not sent.
    Withheld(Label),
}

/// Where a step puts its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListPlace {
    /// The row stays where it is.
    Kept,
    /// The row is new and becomes the last one. A browser that ran the same
    /// handler finds its own row by the way in which the run created it.
    New(Creation),
    /// The row goes behind this one.
    After([u8; 32]),
}

/// What a session learns of the lists of its tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Told {
    /// The page does not understand changes of its lists.
    Nothing,
    Rows,
    /// Also the place in which the run created each row. It tells on what the
    /// handler branched, so a session with limits does not get it.
    Places,
}

/// How a page receives changes of its lists.
pub struct ListDelivery {
    pub told: Told,
    /// Counts the packed changes and the evidence that stays on the server.
    pub bytes: fn(&ListChanges) -> Option<usize>,
}

/// Bound the work of collecting steps and the size of the packed result
/// separately. The browser keeps what its own run did above either limit.
const MAX_LIST_BYTES: usize = 262_144;

/// Collects what `run` changed in the tab of its event. `owner` names the
/// instance and the partition of the tab. Returns nothing if the
/// handler cannot write there. A value that cannot leave the server and come
/// back stays out. The browser may have predicted the handler, but the server
/// does not know with which rows.
pub fn tab_changes(
    plan: &ExecutablePlan,
    handler: HandlerId,
    world: &World,
    run: &Run,
    owner: ([u8; 32], u32),
    labels: &mut LabelDictionary,
    delivery: ListDelivery,
) -> Option<TabChanges> {
    let told = delivery.told;
    let def = plan.handlers.get(&handler)?;
    let mut lists = (told != Told::Nothing)
        .then(|| list_changes(plan, def, world, run, labels, told))
        .flatten();
    let mut rows: PlanSet<_> = lists
        .iter()
        .flatten()
        .filter_map(|(id, list)| list.withheld.is_none().then_some(*id))
        .collect();
    // A later step can withhold a whole list. Only now do we know which
    // row identifiers the browser can restore in other lists and fields.
    for (_, list) in lists.iter_mut().flatten() {
        for step in &mut list.steps {
            if let ListStep::Put { fields, .. } = step {
                for (_, field) in fields {
                    if let ListValue::Stated(value) = field
                        && !references_fit(plan, value, &rows)
                    {
                        let label = value.labels.iter().fold(Label::default(), |all, part| {
                            commonfabric_core_kernel::join_labels(&all, part)
                        });
                        *field = ListValue::Withheld(label);
                    }
                }
            }
        }
    }
    // Measure the values that remain after withholding references. Fields
    // cannot name rows of a list that the answer leaves out.
    if let Some(changes) = &lists
        && (delivery.bytes)(changes).is_none_or(|n| n > MAX_LIST_BYTES)
    {
        lists = None;
        rows.clear();
    }
    let values = session_values(plan, def, world, run, owner, labels, &rows)
        // An older page would take back what its own run did to the other fields.
        .filter(|(_, kept)| kept.is_empty() || told != Told::Nothing);
    let (fields, kept) = values.unzip();
    (fields.is_some() || lists.is_some()).then_some(TabChanges {
        fields,
        kept: kept.unwrap_or_default(),
        lists,
    })
}

/// The values of fields, and the fields whose values stay on the server.
type Fields = (Vec<(FieldUse, views::Field)>, Vec<(FieldUse, Label)>);

/// Whether the browser gets the identities of all the tab rows in a value.
fn references_fit(plan: &ExecutablePlan, value: &views::Field, rows: &PlanSet<RelationId>) -> bool {
    value
        .references
        .values()
        .all(|id| plan.relations[id].scope != Scope::PerSession || rows.contains(id))
}

/// Collects what `run` wrote to the session fields of `instance`. `rows` names
/// the lists that the browser can restore.
fn session_values(
    plan: &ExecutablePlan,
    def: &HandlerDef,
    world: &World,
    run: &Run,
    (instance, partition): ([u8; 32], u32),
    labels: &LabelDictionary,
    rows: &PlanSet<RelationId>,
) -> Option<Fields> {
    if !writes_session(plan, def, world) {
        return None;
    }
    let mut values = PlanTable::new();
    for entry in &run.changes {
        let RowChange::Set(key, field, value) = &entry.change else {
            continue;
        };
        let relation = &plan.relations[&key.relation];
        if relation.scope != Scope::PerSession
            || relation.presence()
            || *key != session_key(instance, key.relation, partition)
        {
            continue;
        }
        // Without the lists, the browser's own run creates the rows of a tab
        // list, with other identities than this run.
        let packed = returnable(plan, world, (key.relation, *field), value, labels)
            .filter(|packed| references_fit(plan, packed, rows));
        let left = match packed {
            Some(packed) => Ok(packed),
            None => Err(whole(value, labels)?),
        };
        let slot = FieldUse {
            relation: key.relation,
            field: *field,
        };
        values.insert(slot, left);
    }
    let mut fields = Fields::default();
    for (slot, left) in values {
        match left {
            Ok(value) => fields.0.push((slot, value)),
            Err(label) => fields.1.push((slot, label)),
        }
    }
    Some(fields)
}

/// The confidentiality of everything in a value.
fn whole(value: &Datum, labels: &LabelDictionary) -> Option<Label> {
    Some(Label {
        integrity: vec![],
        ..views::joined(value, labels).ok()?
    })
}

/// Packs a value that the browser holds from now on. The browser cannot vouch
/// for it, and a later event carries it without its label. A value is therefore
/// returned only if every read of its field adds the same confidentiality again.
fn returnable(
    plan: &ExecutablePlan,
    world: &World,
    (relation, field): (RelationId, FieldId),
    value: &Datum,
    labels: &LabelDictionary,
) -> Option<views::Field> {
    let ty = &plan.relations[&relation].fields[&field].ty;
    let inner = match &*value.value {
        Value::Some(inner) => inner,
        _ => value,
    };
    // The packed form of a pattern reference has no bound inputs.
    if matches!(*inner.value, Value::Reference(Reference::Pattern { .. })) {
        return None;
    }
    let mut packed = views::Field::pack(plan, ty, value, labels).ok()?;
    let declared = world.field_labels.get(&(relation, field))?;
    for label in &mut packed.labels {
        label.integrity.clear();
        if !adds_again(label, declared, labels) {
            return None;
        }
    }
    Some(packed)
}

/// Whether what `declared` restricts is restricted at least as `label` says.
fn adds_again(label: &Label, declared: &TimedLabel, labels: &LabelDictionary) -> bool {
    let Ok(declared) = labels.resolve(declared) else {
        return false;
    };
    let mut clauses = label.confidentiality.iter();
    clauses.all(|clause| declared.confidentiality().contains(clause))
}

/// Collects what `run` changed in the lists of the tab.
fn list_changes(
    plan: &ExecutablePlan,
    def: &HandlerDef,
    world: &World,
    run: &Run,
    labels: &mut LabelDictionary,
    told: Told,
) -> Option<ListChanges> {
    let is_list = |id: RelationId| {
        (plan.relations.get(&id)).is_some_and(|of| of.scope == Scope::PerSession && !of.presence())
            && !world.inputs.values().any(|(own, _)| own.relation == id)
    };
    let effects = &def.effects;
    let set = session_writes(plan, def);
    let written = (effects.creates.iter().chain(&effects.removes).copied())
        .chain(set.iter().map(|used| used.relation));
    let mut lists: PlanTable<_, _> = (written.filter(|&id| is_list(id)))
        .map(|id| (id, ListChange::default()))
        .collect();
    // Where the run created rows of each list.
    let mut sites = PlanSet::new();
    let mut bytes = 0;
    for entry in &run.changes {
        let key = match &entry.change {
            RowChange::Create(key, _)
            | RowChange::Set(key, ..)
            | RowChange::MoveAfter(key, _)
            | RowChange::Remove(key) => key,
            _ => continue,
        };
        if !is_list(key.relation) {
            continue;
        }
        bytes += 36 + size(&entry.change);
        if bytes > MAX_LIST_BYTES {
            return None;
        }
        let made = match &entry.change {
            RowChange::Create(..) => Some(*run.observations.allocations.get(&key.id)?),
            _ => None,
        };
        sites.extend(made.map(|made| (made.site, key.relation)));
        let list = lists.entry(key.relation).or_default();
        // The number of its rows, and which ones they are, says what the run
        // read before it changed them.
        let declared = crate::cfc::membership(world, key.relation, labels).ok()?;
        let decided = decided(entry, labels)?;
        if !adds_again(&decided, &declared, labels) {
            let known = list.withheld.take().unwrap_or_default();
            list.withheld = Some(commonfabric_core_kernel::join_labels(&known, &decided));
        }
        if list.withheld.is_some() {
            continue;
        }
        list.label = confidential(&declared, labels)?;
        let say = |field, value| {
            let slot = (key.relation, field);
            Some(match returnable(plan, world, slot, value, labels) {
                Some(value) => ListValue::Stated(value),
                None => ListValue::Withheld(whole(value, labels)?),
            })
        };
        let id = *key.id.as_bytes();
        let step = match (&entry.change, made) {
            (RowChange::Create(_, row), Some(mut made)) => {
                made.place = made.place.filter(|_| told == Told::Places);
                let mut fields = vec![];
                for (&field, value) in &row.fields {
                    fields.push((field, say(field, value)?));
                }
                ListStep::Put {
                    id,
                    place: ListPlace::New(made),
                    fields,
                }
            }
            (RowChange::Set(_, field, value), _) => ListStep::Put {
                id,
                place: ListPlace::Kept,
                fields: vec![(*field, say(*field, value)?)],
            },
            (RowChange::MoveAfter(_, previous), _) => ListStep::Put {
                id,
                place: ListPlace::After(*previous.id.as_bytes()),
                fields: vec![],
            },
            _ => ListStep::Remove { id },
        };
        list.steps.push(step);
    }
    // One place in a handler can create rows of two lists. The ordinals of the
    // one list then count the rows of the other one too.
    loop {
        let spread = sites.iter().find_map(|(site, id)| {
            let cause = lists[id].withheld.clone()?;
            let other = sites
                .iter()
                .find(|(other, id)| other == site && lists[id].withheld.is_none())?;
            Some((other.1, cause))
        });
        let Some((id, cause)) = spread else { break };
        lists.entry(id).or_default().withheld = Some(cause);
    }
    for list in lists.values_mut().filter(|list| list.withheld.is_some()) {
        list.label = Label::default();
        list.steps.clear();
    }
    (!lists.is_empty()).then(|| lists.into_iter().collect())
}

/// The confidentiality of whatever decided that `entry` changes a list. The one
/// of a value stands beside the value, with that of what decided to set it.
fn decided(entry: &Staged, labels: &LabelDictionary) -> Option<Label> {
    match &entry.change {
        RowChange::Set(..) => Some(Label::default()),
        RowChange::Create(_, row) => Some(commonfabric_core_kernel::join_labels(
            &confidential(&entry.label, labels)?,
            &confidential(&row.existence, labels)?,
        )),
        _ => confidential(&entry.label, labels),
    }
}

fn confidential(label: &TimedLabel, labels: &LabelDictionary) -> Option<Label> {
    let label = views::portable(labels, label).ok()?;
    Some(Label {
        integrity: vec![],
        ..label
    })
}

/// The memory that the values of a change take.
fn size(change: &RowChange) -> usize {
    fn of(value: &Datum) -> usize {
        value.value.allocation_bytes() + value.children().map(of).sum::<usize>()
    }
    match change {
        RowChange::Create(_, row) => row.fields.values().map(of).sum(),
        RowChange::Set(_, _, value) => of(value),
        _ => 0,
    }
}

impl TabChanges {
    /// Adds the part that `other` has.
    pub(super) fn join(&mut self, other: Self) -> Result<(), Refusal> {
        if self.fields.is_some() && other.fields.is_some()
            || self.lists.is_some() && other.lists.is_some()
            || !self.kept.is_empty() && !other.kept.is_empty()
        {
            return Err(Refusal::InvalidInput);
        }
        self.fields = self.fields.take().or(other.fields);
        self.lists = self.lists.take().or(other.lists);
        self.kept.extend(other.kept);
        Ok(())
    }

    /// The label of every value and every list, also of one that is withheld.
    pub(super) fn labels(&self) -> impl Iterator<Item = &Label> {
        let fields = self
            .fields
            .iter()
            .flatten()
            .flat_map(|(_, value)| &value.labels)
            .chain(self.kept.iter().map(|(_, label)| label));
        let lists = || self.lists.iter().flatten().map(|(_, list)| list);
        let steps = lists().flat_map(|list| &list.steps);
        let rows = steps.flat_map(|step| match step {
            ListStep::Put { fields, .. } => fields.as_slice(),
            ListStep::Remove { .. } => &[],
        });
        let rows = rows.flat_map(|(_, value)| match value {
            ListValue::Stated(value) => value.labels.as_slice(),
            ListValue::Withheld(label) => std::slice::from_ref(label),
        });
        let of_lists = lists().flat_map(|list| list.withheld.iter().chain([&list.label]));
        fields.chain(rows).chain(of_lists)
    }
}

impl SessionResult {
    /// The rows that this browser's own run created too, by the identifiers that
    /// the server gave them. The place says that both are the same row. Without
    /// one, as in a loop, the values have to be equal. If one of them is
    /// withheld, both runs also have to agree on the number of rows. `edits` is
    /// what the own run did.
    fn own_rows(
        &self,
        plan: &ExecutablePlan,
        allocations: &PlanTable<Id, Creation>,
        edits: &[Staged],
        labels: &mut LabelDictionary,
    ) -> Vec<(Id, Id)> {
        let agree = |relation, site, list: &ListChange| {
            let new = |step: &&ListStep| matches!(step, ListStep::Put { place: ListPlace::New(made), .. } if made.site == site);
            let own = |edit: &&Staged| {
                matches!(&edit.change, RowChange::Create(key, _) if key.relation == relation
                    && allocations.get(&key.id).is_some_and(|made| made.site == site))
            };
            list.steps.iter().filter(new).count() == edits.iter().filter(own).count()
        };
        let mut found = Vec::new();
        for (relation, list) in self.changes.lists.iter().flatten() {
            for step in &list.steps {
                let ListStep::Put {
                    id,
                    place: ListPlace::New(made),
                    fields,
                } = step
                else {
                    continue;
                };
                let mut same = |own: &Row| {
                    own.fields.len() == fields.len()
                        && fields.iter().all(|(field, value)| {
                            let ListValue::Stated(value) = value else {
                                return agree(*relation, made.site, list);
                            };
                            let ty = plan
                                .relations
                                .get(relation)
                                .and_then(|r| r.fields.get(field));
                            let value = ty.and_then(|ty| value.restore(plan, &ty.ty, labels).ok());
                            value.is_some_and(|value| {
                                (own.fields.get(field))
                                    .is_some_and(|own| matching::same(own, &value))
                            })
                        })
                };
                let own = edits.iter().find_map(|edit| match &edit.change {
                    RowChange::Create(key, row)
                        if key.relation == *relation
                            && (allocations.get(&key.id)).is_some_and(|own| {
                                own.site == made.site
                                    && match made.place {
                                        Some(_) => own.place == made.place,
                                        None => own.ordinal == made.ordinal && same(row),
                                    }
                            }) =>
                    {
                        Some(key.id)
                    }
                    _ => None,
                });
                if let Some(own) = own {
                    found.push((image::parse_id(id), own));
                }
            }
        }
        // Nothing tells two rows of one place apart.
        let counted = found.clone();
        found.retain(|(_, own)| counted.iter().filter(|(_, other)| other == own).count() == 1);
        found
    }

    /// Restores the writes under the keys that this browser uses for them. Its
    /// own run made `edits` and created the rows in `allocations`.
    pub(super) fn restore(
        &self,
        plan: &ExecutablePlan,
        (owner, partition): ([u8; 32], u32),
        allocations: &PlanTable<Id, Creation>,
        edits: &[Staged],
        labels: &mut LabelDictionary,
    ) -> Result<Vec<Staged>, Refusal> {
        let own = self.own_rows(plan, allocations, edits, labels);
        // What the own run left in a field of a row.
        let left = |row: &RowKey, field: FieldId| {
            edits.iter().rev().find_map(|edit| match &edit.change {
                RowChange::Set(key, of, value) if key == row && *of == field => Some(value.clone()),
                RowChange::Create(key, made) if key == row => made.fields.get(&field).cloned(),
                _ => None,
            })
        };
        let session = |id: &RelationId| {
            (plan.relations.get(id))
                .filter(|def| def.scope == Scope::PerSession && !def.presence())
                .ok_or(Refusal::InvalidInput)
        };
        let public = labels.public();
        let mut classes = PlanTable::new();
        for (relation, list) in self.changes.lists.iter().flatten() {
            let label = labels.intern(list.label.clone());
            classes.insert(*relation, label.map_err(|_| Refusal::Refused)?);
        }
        let staged = |label: &TimedLabel, destination, change| Staged {
            bound_verbs: Default::default(),
            text: None,
            label: label.clone(),
            destination,
            site: InstructionSite {
                function: FunctionId(0),
                block_path: vec![],
                instruction: 0,
            },
            change,
        };
        let mut read = |relation: RelationId, field: FieldId, value: &views::Field| {
            let field = (session(&relation)?.fields.get(&field)).ok_or(Refusal::InvalidInput)?;
            let mut value = value.restore(plan, &field.ty, labels)?;
            for &(id, own) in &own {
                rewrite_reference(&mut value, id, own);
            }
            Ok::<_, Refusal>(value)
        };
        let mut restored = Vec::new();
        for (slot, value) in self.changes.fields.iter().flatten() {
            let value = read(slot.relation, slot.field, value)?;
            let key = session_key(owner, slot.relation, partition);
            restored.push(staged(
                &public,
                Destination::Field(slot.relation, slot.field),
                RowChange::Set(key, slot.field, value),
            ));
        }
        for (relation, list) in self.changes.lists.iter().flatten() {
            let relation = *relation;
            session(&relation)?;
            let label = &classes[&relation];
            let row = |id: &[u8; 32]| {
                let id = image::parse_id(id);
                let known = own.iter().find(|(of_server, _)| *of_server == id);
                RowKey {
                    relation,
                    id: known.map_or(id, |(_, own)| *own),
                }
            };
            let of_list = Destination::Membership(relation);
            let new = |id: &[u8; 32]| {
                list.steps.iter().any(|step| {
                    matches!(step, ListStep::Put { id: of, place: ListPlace::New(_), .. } if of == id)
                })
            };
            for step in &list.steps {
                let (id, place, fields) = match step {
                    ListStep::Put { id, place, fields } => (id, place, fields),
                    ListStep::Remove { id } => {
                        restored.push(staged(label, of_list.clone(), RowChange::Remove(row(id))));
                        continue;
                    }
                };
                let key = row(id);
                let mut values = PlanTable::new();
                for (field, value) in fields {
                    let value = match (value, left(&key, *field)) {
                        (ListValue::Stated(value), _) => read(relation, *field, value)?,
                        (ListValue::Withheld(_), Some(own)) => own,
                        (ListValue::Withheld(_), None) if new(id) => {
                            Datum::new(Value::Reason(UnavailableReason::Error), public.clone())
                        }
                        // The page keeps what the row already has.
                        (ListValue::Withheld(_), None) => continue,
                    };
                    values.insert(*field, value);
                }
                if let ListPlace::New(_) = place {
                    let made = Row {
                        existence: label.clone(),
                        fields: values,
                    };
                    restored.push(staged(label, of_list.clone(), RowChange::Create(key, made)));
                    continue;
                }
                if let ListPlace::After(previous) = place {
                    let moved = RowChange::MoveAfter(key.clone(), row(previous));
                    restored.push(staged(label, of_list.clone(), moved));
                }
                for (field, value) in values {
                    restored.push(staged(
                        &public,
                        Destination::Field(relation, field),
                        RowChange::Set(key.clone(), field, value),
                    ));
                }
            }
        }
        Ok(restored)
    }

    /// Whether the server's run decides what `edit` writes.
    pub(super) fn replaces(
        &self,
        plan: &ExecutablePlan,
        edit: &Staged,
        owner: [u8; 32],
        partition: u32,
    ) -> bool {
        let key = match &edit.change {
            RowChange::Set(key, ..)
            | RowChange::Create(key, _)
            | RowChange::MoveAfter(key, _)
            | RowChange::Remove(key) => key,
            _ => return false,
        };
        let relation = &plan.relations[&key.relation];
        if relation.scope != Scope::PerSession || relation.presence() {
            return false;
        }
        if *key == session_key(owner, key.relation, partition) {
            let kept = |of: FieldId| {
                (self.changes.kept.iter())
                    .any(|(slot, _)| slot.relation == key.relation && slot.field == of)
            };
            return self.changes.fields.is_some()
                && !matches!(&edit.change, RowChange::Set(_, field, _) if kept(*field));
        }
        let mut lists = self.changes.lists.iter().flatten();
        lists.any(|(id, list)| *id == key.relation && list.withheld.is_none())
    }
}
