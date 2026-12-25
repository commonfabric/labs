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
    /// Whether the tab may not learn what changed. There are no steps then, and
    /// the browser keeps what its own run did.
    pub withheld: bool,
}

/// One change of a list.
#[derive(Clone, Debug, PartialEq)]
pub enum ListStep {
    Put {
        id: [u8; 32],
        place: ListPlace,
        /// The values that change. A new row has all of its values here.
        fields: Vec<(FieldId, views::Field)>,
    },
    Remove {
        id: [u8; 32],
    },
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
    told: Told,
) -> Option<TabChanges> {
    let def = plan.handlers.get(&handler)?;
    let lists = (told != Told::Nothing)
        .then(|| list_changes(plan, def, world, run, labels, told))
        .flatten();
    let rows = (lists.as_ref()).is_some_and(|lists| lists.iter().all(|(_, list)| !list.withheld));
    let fields = session_values(plan, def, world, run, owner, labels, rows);
    (fields.is_some() || lists.is_some()).then_some(TabChanges { fields, lists })
}

/// Collects what `run` wrote to the session fields of `instance`, or nothing if
/// one of the values has to stay out. `rows` says whether the tab learns the
/// identifiers of the rows that the run created in it.
fn session_values(
    plan: &ExecutablePlan,
    def: &HandlerDef,
    world: &World,
    run: &Run,
    (instance, partition): ([u8; 32], u32),
    labels: &LabelDictionary,
    rows: bool,
) -> Option<Vec<(FieldUse, views::Field)>> {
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
        let packed = returnable(plan, world, (key.relation, *field), value, labels)?;
        // Without the lists, the browser's own run creates the rows of a tab
        // list, with other identities than this run.
        let of_tab = |id| plan.relations[id].scope == Scope::PerSession;
        if !rows && packed.references.values().any(of_tab) {
            return None;
        }
        let slot = FieldUse {
            relation: key.relation,
            field: *field,
        };
        values.insert(slot, packed);
    }
    Some(values.into_iter().collect())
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
    let through = waiting::through(plan, def, &effects.writes_through_parameters);
    let set = effects.writes.iter().chain(&through);
    let written = (effects.creates.iter().chain(&effects.removes).copied())
        .chain(set.map(|used| used.relation));
    let mut lists: PlanTable<_, _> = (written.filter(|&id| is_list(id)))
        .map(|id| (id, ListChange::default()))
        .collect();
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
        let list = lists.entry(key.relation).or_default();
        // The number of its rows, and which ones they are, says what the run
        // read before it changed them.
        let declared = crate::cfc::membership(world, key.relation, labels).ok();
        let open = declared.filter(|declared| permits(entry, declared, labels));
        let label = open.and_then(|declared| views::portable(labels, &declared).ok());
        list.withheld |= label.is_none();
        list.label = Label {
            confidentiality: label.map_or_else(Vec::new, |label| label.confidentiality),
            ..Default::default()
        };
        if list.withheld {
            list.steps.clear();
            continue;
        }
        let id = *key.id.as_bytes();
        let step = match &entry.change {
            RowChange::Create(_, row) => {
                let mut made = *run.observations.allocations.get(&key.id)?;
                made.place = made.place.filter(|_| told == Told::Places);
                let fields = (row.fields.iter()).map(|(&field, value)| {
                    (field, kept(plan, world, key.relation, field, value, labels))
                });
                ListStep::Put {
                    id,
                    place: ListPlace::New(made),
                    fields: fields.collect(),
                }
            }
            RowChange::Set(_, field, value) => ListStep::Put {
                id,
                place: ListPlace::Kept,
                fields: vec![(
                    *field,
                    kept(plan, world, key.relation, *field, value, labels),
                )],
            },
            RowChange::MoveAfter(_, previous) => ListStep::Put {
                id,
                place: ListPlace::After(*previous.id.as_bytes()),
                fields: vec![],
            },
            _ => ListStep::Remove { id },
        };
        list.steps.push(step);
    }
    (!lists.is_empty()).then(|| lists.into_iter().collect())
}

/// Whether the tab may learn that `entry` changed a list.
fn permits(entry: &Staged, declared: &TimedLabel, labels: &LabelDictionary) -> bool {
    let known = |label: &TimedLabel| {
        (labels.resolve(label)).is_ok_and(|label| {
            let confidentiality = label.confidentiality().to_vec();
            let label = Label {
                confidentiality,
                ..Default::default()
            };
            adds_again(&label, declared, labels)
        })
    };
    // The label of a value stands beside the value.
    match &entry.change {
        RowChange::Set(..) => true,
        RowChange::Create(_, row) => known(&entry.label) && known(&row.existence),
        _ => known(&entry.label),
    }
}

/// A value of a row, or that the row has one which the tab does not get.
fn kept(
    plan: &ExecutablePlan,
    world: &World,
    relation: RelationId,
    field: FieldId,
    value: &Datum,
    labels: &LabelDictionary,
) -> views::Field {
    returnable(plan, world, (relation, field), value, labels).unwrap_or_else(|| views::Field {
        wrapped: false,
        reason: Some(UnavailableReason::Error),
        value: None,
        labels: vec![Label::default()],
        references: Default::default(),
    })
}

impl TabChanges {
    /// Adds the part that `other` has.
    pub(super) fn join(&mut self, other: Self) -> Result<(), Refusal> {
        if self.fields.is_some() && other.fields.is_some()
            || self.lists.is_some() && other.lists.is_some()
        {
            return Err(Refusal::InvalidInput);
        }
        self.fields = self.fields.take().or(other.fields);
        self.lists = self.lists.take().or(other.lists);
        Ok(())
    }

    /// The label of every value and every list.
    pub(super) fn labels(&self) -> impl Iterator<Item = &Label> {
        let lists = self.lists.iter().flatten().map(|(_, list)| &list.label);
        let fields = self.fields.iter().flatten().map(|(_, value)| value);
        let steps = (self.lists.iter().flatten()).flat_map(|(_, list)| &list.steps);
        let rows = steps.flat_map(|step| match step {
            ListStep::Put { fields, .. } => fields.as_slice(),
            ListStep::Remove { .. } => &[],
        });
        fields
            .chain(rows.map(|(_, value)| value))
            .flat_map(|value| &value.labels)
            .chain(lists)
    }
}

impl SessionResult {
    /// The rows that this browser's own run created too, by the identifiers that
    /// the server gave them. The place says that both are the same row. Without
    /// one, as in a loop, the values have to be equal. `edits` is
    /// what the own run did.
    fn own_rows(
        &self,
        plan: &ExecutablePlan,
        allocations: &PlanTable<Id, Creation>,
        edits: &[Staged],
        labels: &mut LabelDictionary,
    ) -> Vec<(Id, Id)> {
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
                            let ty = plan
                                .relations
                                .get(relation)
                                .and_then(|r| r.fields.get(field));
                            let value = ty.and_then(|ty| value.restore(plan, &ty.ty, labels).ok());
                            value.is_some_and(|value| {
                                (own.fields.get(field)).is_some_and(|own| own.value == value.value)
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
        let mut edits = Vec::new();
        for (slot, value) in self.changes.fields.iter().flatten() {
            let value = read(slot.relation, slot.field, value)?;
            let key = session_key(owner, slot.relation, partition);
            edits.push(staged(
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
            for step in &list.steps {
                let (id, place, fields) = match step {
                    ListStep::Put { id, place, fields } => (id, place, fields),
                    ListStep::Remove { id } => {
                        edits.push(staged(label, of_list.clone(), RowChange::Remove(row(id))));
                        continue;
                    }
                };
                let key = row(id);
                let mut values = PlanTable::new();
                for (field, value) in fields {
                    values.insert(*field, read(relation, *field, value)?);
                }
                if let ListPlace::New(_) = place {
                    let made = Row {
                        existence: label.clone(),
                        fields: values,
                    };
                    edits.push(staged(label, of_list.clone(), RowChange::Create(key, made)));
                    continue;
                }
                if let ListPlace::After(previous) = place {
                    let moved = RowChange::MoveAfter(key.clone(), row(previous));
                    edits.push(staged(label, of_list.clone(), moved));
                }
                for (field, value) in values {
                    edits.push(staged(
                        &public,
                        Destination::Field(relation, field),
                        RowChange::Set(key.clone(), field, value),
                    ));
                }
            }
        }
        Ok(edits)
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
            return self.changes.fields.is_some();
        }
        let mut lists = self.changes.lists.iter().flatten();
        lists.any(|(id, list)| *id == key.relation && !list.withheld)
    }
}
