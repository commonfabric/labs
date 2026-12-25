//! Who is in the lists that labels of this space name.
//!
//! A label can admit whoever a list names at the time of the read
//! ([`Atom::Group`]). This relation answers that question for the lists of the
//! space's own instances. All handles of an open store share it, and a commit
//! that changes a list changes the relation with it. A list of another space is
//! not here, so a value that names one stays withheld.
// SPEC-PENDING https://github.com/commonfabric/specs/pull/174

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, RwLock, RwLockWriteGuard},
};

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldId, FieldUse, InputId, RelationId},
};
use commonfabric_core_kernel::{Atom, Group};

use crate::{
    binding::{Error, Result, Snapshot},
    events::PrincipalId,
    instances::{Link, Source},
    schema::{RelationKey, Value},
};

/// The row where a list is stored. It need not exist yet.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Place {
    /// The shared state of an instance has one row of a relation.
    State(RelationKey, [u8; 32]),

    /// The row that a linked input names.
    Row(RelationKey, [u8; 32]),
}

/// The rows that hold a list, and the lists that each one holds.
pub(crate) type Rows = BTreeMap<Place, BTreeSet<Group>>;

/// A shared view of who is in which list.
#[derive(Clone, Default)]
pub struct Lists(Arc<RwLock<Relation>>);

#[derive(Default)]
struct Relation {
    /// Every list of this space that a label names.
    lists: BTreeMap<Group, List>,
    rows: Arc<Rows>,
    people: HashMap<PrincipalId, Named>,
    fenced: bool,
}

/// The lists that name one person.
#[derive(Default)]
struct Named {
    groups: Arc<BTreeSet<Group>>,

    /// The last second of the lists that come from a row with an end.
    until: BTreeMap<Group, i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct List {
    people: BTreeSet<PrincipalId>,
    row: Option<Place>,
    until: Option<i64>,
}

impl Lists {
    /// The fact about the lists that name `person` at `time`, in seconds.
    pub fn naming(&self, person: PrincipalId, time: u64) -> Option<Atom> {
        let state = self.0.read().expect("list relation");
        let named = state.people.get(&person).filter(|_| !state.fenced)?;
        let ended = |group: &Group| named.until.get(group).is_some_and(|&end| end < time as i64);
        let groups = if named.until.keys().any(ended) {
            let current = named.groups.iter().filter(|group| !ended(group));
            Arc::new(current.copied().collect())
        } else {
            named.groups.clone()
        };
        (!groups.is_empty()).then(|| Atom::InGroups {
            principal: MlDsa65Did::from_digest(person.0).as_str().into(),
            groups,
        })
    }

    /// The next second in which a list that names `person` at `time` is over
    /// because its row is.
    pub fn until(&self, person: PrincipalId, time: u64) -> Option<i64> {
        let state = self.0.read().expect("list relation");
        let ends = state.people.get(&person)?.until.values();
        ends.copied().filter(|&end| end >= time as i64).min()
    }

    pub(crate) fn rows(&self) -> Arc<Rows> {
        self.0.read().expect("list relation").rows.clone()
    }

    /// Reads the changed lists in the transaction that changes them. The result
    /// blocks other readers of the relation until the transaction has ended.
    pub(crate) fn stage(
        &self,
        snapshot: &Snapshot<'_>,
        changes: Changes,
    ) -> Result<Option<Publication<'_>>> {
        let mut groups: BTreeSet<Group> = changes.named.into_iter().collect();
        {
            let state = self.0.read().expect("list relation");
            groups.retain(|group| !state.lists.contains_key(group));
            if changes.plans {
                groups.extend(state.lists.keys());
            } else if !changes.instances.is_empty() {
                let changed = |group: &&Group| changes.instances.contains(&group.instance);
                groups.extend(state.lists.keys().filter(changed));
            }
            let rows = changes.rows.iter().filter_map(|row| state.rows.get(row));
            groups.extend(rows.flatten());
        }
        if groups.is_empty() {
            return Ok(None);
        }
        let space = crate::space::genesis::space(snapshot.db())?;
        let lists = groups
            .into_iter()
            .filter(|group| Some(group.space) == space)
            .map(|group| Ok((group, read(snapshot, &group)?)))
            .collect::<Result<_>>()?;
        let state = self.0.write().expect("list relation");
        if state.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        Ok(Some(Publication { state, lists }))
    }
}

/// What a transaction did to the lists that labels name.
#[derive(Default)]
pub(crate) struct Changes {
    /// Instances whose inputs changed.
    pub instances: BTreeSet<[u8; 32]>,

    /// Changed rows out of [`Lists::rows`].
    pub rows: BTreeSet<Place>,

    /// Lists in new labels.
    pub named: Vec<Group>,

    /// Whether an instance runs another plan.
    pub plans: bool,
}

/// Blocks the readers of the relation across the SQLite commit boundary.
pub(crate) struct Publication<'a> {
    state: RwLockWriteGuard<'a, Relation>,
    lists: Vec<(Group, List)>,
}

impl Publication<'_> {
    pub(crate) fn finish<T>(mut self, result: &Result<T>) {
        match result {
            Ok(_) => {
                for (group, list) in self.lists {
                    self.state.replace(group, list);
                }
            }
            Err(Error::CommitOutcomeIndeterminate) => self.state.fenced = true,
            Err(_) => {}
        }
    }
}

impl Relation {
    /// Changes the entries of the people who come or leave, and no others.
    fn replace(&mut self, group: Group, list: List) {
        let prior = self.lists.insert(group, list.clone()).unwrap_or_default();
        if prior.row != list.row {
            let rows = Arc::make_mut(&mut self.rows);
            if let Some(row) = prior.row
                && let Some(groups) = rows.get_mut(&row)
            {
                groups.remove(&group);
                if groups.is_empty() {
                    rows.remove(&row);
                }
            }
            if let Some(row) = list.row {
                rows.entry(row).or_default().insert(group);
            }
        }
        for person in prior.people.difference(&list.people) {
            if let Some(named) = self.people.get_mut(person) {
                Arc::make_mut(&mut named.groups).remove(&group);
                named.until.remove(&group);
                if named.groups.is_empty() {
                    self.people.remove(person);
                }
            }
        }
        for &person in &list.people {
            let named = self.people.entry(person).or_default();
            if !prior.people.contains(&person) {
                Arc::make_mut(&mut named.groups).insert(group);
            }
            match list.until {
                Some(end) => named.until.insert(group, end),
                None => named.until.remove(&group),
            };
        }
    }
}

/// Reads one list. A list that is missing, empty or malformed names nobody. The
/// stored field counts before the value that the instance was given.
fn read(snapshot: &Snapshot<'_>, group: &Group) -> Result<List> {
    let id = Id::from_bytes(group.instance);
    let Some(instance) = found(snapshot.instance(id))? else {
        return Ok(List::default());
    };
    let binding = found(snapshot.binding(id, InputId(group.input)))?;
    if let Some(binding) = &binding
        && let Source::Reference(link) = &binding.source
    {
        if binding.fields.values().any(|field| *field != link.field) {
            return Ok(List::default());
        }
        return linked(snapshot, link);
    }
    let key = RelationKey {
        lineage: instance.lineage,
        relation: RelationId(group.relation),
    };
    let stored = found(state(snapshot, key, group))?;
    let people = match (stored, binding.map(|binding| binding.source)) {
        (Some(value), _) => people(&value),
        (None, Some(Source::Value(value))) => people(&value.value),
        _ => BTreeSet::new(),
    };
    Ok(List {
        people,
        row: Some(Place::State(key, group.instance)),
        until: None,
    })
}

/// The value of the field in the shared state of the list's instance.
fn state(snapshot: &Snapshot<'_>, key: RelationKey, group: &Group) -> Result<Option<Value>> {
    if !snapshot.relations().contains(&key) {
        return Ok(None);
    }
    for id in snapshot.collection_ids(key, &group.instance)? {
        let row = snapshot.get(key, &id)?.filter(|row| row.partition == 0);
        if let Some(value) = row.and_then(|mut row| row.fields.remove(&group.field)) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// Reads a list out of a row of another instance.
fn linked(snapshot: &Snapshot<'_>, link: &Link) -> Result<List> {
    let provider = Id::from_bytes(link.instance);
    let Some(provider) = found(snapshot.instance(provider))? else {
        return Ok(List::default());
    };
    let key = RelationKey {
        lineage: provider.lineage,
        relation: RelationId(link.relation),
    };
    let (people, until) = found(field(snapshot, key, link))?.unwrap_or_default();
    Ok(List {
        people,
        row: Some(Place::Row(key, link.row)),
        until,
    })
}

/// Something that cannot be decoded counts as missing. Only a failure of the
/// database itself stops the commit.
fn found<T>(result: Result<Option<T>>) -> Result<Option<T>> {
    match result {
        Err(Error::Format(_) | Error::Plan(_)) => Ok(None),
        result => result,
    }
}

/// The people in a field of another instance's row, and the row's last second.
/// A field whose type requires evidence names nobody, because the store does
/// not check evidence.
fn field(
    snapshot: &Snapshot<'_>,
    key: RelationKey,
    link: &Link,
) -> Result<Option<(BTreeSet<PrincipalId>, Option<i64>)>> {
    let Some(row) = snapshot.get(key, &link.row)? else {
        return Ok(None);
    };
    if link.writable
        || row.owner != link.instance
        || row.partition != 0
        || row.reference_labels.contains_key(&link.field)
    {
        return Ok(None);
    }
    let Some(provider) = snapshot.instance(Id::from_bytes(link.instance))? else {
        return Ok(None);
    };
    let Some(plan) = snapshot.retained_plan(provider.plan)? else {
        return Ok(None);
    };
    let column = FieldUse {
        relation: key.relation,
        field: FieldId(link.field),
    };
    // Each person or session has its own value of a scoped field, and a list is
    // the same for everybody.
    if plan.interface.field_scopes.contains_key(&column) {
        return Ok(None);
    }
    let relation = plan.relations.get(&column.relation);
    let field = relation.and_then(|relation| relation.fields.get(&column.field));
    if field.is_none_or(|field| field.ty.requires_integrity.is_some()) {
        return Ok(None);
    }
    let value = row.fields.get(&link.field);
    Ok(value.map(|value| (people(value), row.expiry.map(|end| end.0))))
}

/// The people that a value names. A part that is not a person makes the whole
/// value unusable, as it does for a role of a pattern.
fn people(value: &Value) -> BTreeSet<PrincipalId> {
    let person = |value: &Value| {
        let (Value::Text(bytes) | Value::Opaque(bytes)) = value else {
            return None;
        };
        let did: MlDsa65Did = std::str::from_utf8(bytes).ok()?.parse().ok()?;
        Some(PrincipalId(did.digest()))
    };
    let people: Option<BTreeSet<_>> = match value {
        Value::Array(items) => items.iter().map(|item| person(item.as_ref()?)).collect(),
        value => person(value).map(|person| [person].into()),
    };
    people.unwrap_or_default()
}
