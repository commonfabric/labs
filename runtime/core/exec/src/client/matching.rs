//! Decides whether the rows that the server created are those that a
//! prediction created, and what becomes of a session value if they are not.

use super::*;
use crate::{Reference, RowKey};
use commonfabric_core_ir::identity::Id;

/// What a run created, with the values it left there. A row that the run
/// removed again has none.
type Created<'a> = PlanTable<&'a RowKey, Option<PlanTable<FieldId, &'a Datum>>>;

fn created(edits: &[Staged], counts: impl Fn(&RowKey) -> bool) -> Created<'_> {
    let mut rows = Created::new();
    for edit in edits {
        match &edit.change {
            RowChange::Create(key, row) if counts(key) => {
                let fields = crate::map_vec(row.fields.iter(), |(&id, value)| (id, value));
                rows.insert(key, Some(crate::table(fields)));
            }
            RowChange::Set(key, field, value) => {
                if let Some(Some(fields)) = rows.get_mut(key) {
                    fields.insert(*field, value);
                }
            }
            RowChange::Remove(key) => {
                if let Some(fields) = rows.get_mut(key) {
                    *fields = None;
                }
            }
            _ => {}
        }
    }
    rows
}

/// Whether the row belongs to the tab alone.
pub fn in_session(plan: &ExecutablePlan, key: &RowKey) -> bool {
    plan.relations[&key.relation].scope == Scope::PerSession
}

/// Gives the server's identifier of each row that the run created, if the
/// server created rows at the same places and the page shows them with the
/// same content. Whatever the page cannot compare counts as different.
///
/// `counts` tells which of the created rows are compared, and `minted` lists
/// what the server created in their place, by site and ordinal. `known` holds
/// the identifiers of rows from earlier events, and of rows of this event that
/// were paired in another way. `confirmed` finds a row that the page holds with
/// all its fields.
pub fn same_rows<'a>(
    plan: &ExecutablePlan,
    edits: &[Staged],
    made: &PlanTable<Id, Creation>,
    counts: impl Fn(&RowKey) -> bool,
    minted: &PlanMap<(SiteId, u64), Id>,
    known: &PlanMap<Id, Id>,
    confirmed: impl Fn(&RowKey) -> Option<&'a Row>,
) -> Option<PlanMap<Id, Id>> {
    let created = created(edits, counts);
    if created.len() != minted.len() {
        return None;
    }
    let mut names = known.clone();
    for key in created.keys() {
        let made = made.get(&key.id)?;
        names.insert(key.id, *minted.get(&(made.site, made.ordinal))?);
    }
    for (key, fields) in &created {
        let Some(fields) = fields else { continue };
        let row = confirmed(&RowKey {
            relation: key.relation,
            id: names[&key.id],
        })?;
        let present = |value: &&Datum| *value.value != Value::Undefined;
        for field in plan.relations[&key.relation].fields.keys() {
            let ours = fields.get(field).copied().filter(present);
            let theirs = row.fields.get(field).filter(present);
            let same = match (ours, theirs) {
                (Some(ours), Some(theirs)) => same(ours, theirs, &names),
                (None, None) => true,
                _ => false,
            };
            if !same {
                return None;
            }
        }
    }
    Some(
        crate::map_vec(created.keys(), |key| (key.id, names[&key.id]))
            .into_iter()
            .collect(),
    )
}

/// Compares two values without their labels. A reference in `ours` can name a
/// row by the identifier that the page gave it.
fn same(ours: &Datum, theirs: &Datum, names: &PlanMap<Id, Id>) -> bool {
    let named = |ours: &Id, theirs: &Id| names.get(ours).unwrap_or(ours) == theirs;
    let row = |ours: &RowKey, theirs: &RowKey| {
        ours.relation == theirs.relation && named(&ours.id, &theirs.id)
    };
    let nested = match (&*ours.value, &*theirs.value) {
        (Value::Reference(ours), Value::Reference(theirs)) => match (ours, theirs) {
            (Reference::Row(ours), Reference::Row(theirs)) => return row(ours, theirs),
            (
                Reference::Field { row: a, field, .. },
                Reference::Field {
                    row: b,
                    field: other,
                    ..
                },
            ) => return field == other && row(a, b),
            (Reference::Handle(ours), Reference::Handle(theirs)) => return named(ours, theirs),
            (
                Reference::Pattern {
                    use_id: a,
                    bindings: x,
                },
                Reference::Pattern {
                    use_id: b,
                    bindings: y,
                },
            ) => a == b && x.keys().eq(y.keys()),
            _ => return ours == theirs,
        },
        (Value::Record(ours), Value::Record(theirs)) => ours.keys().eq(theirs.keys()),
        (Value::Object(ours), Value::Object(theirs)) => ours
            .iter()
            .map(|(name, _)| name)
            .eq(theirs.iter().map(|(name, _)| name)),
        (Value::Union { tag: ours, .. }, Value::Union { tag: theirs, .. }) => ours == theirs,
        (Value::Some(_), Value::Some(_)) => true,
        (Value::Array(ours), Value::Array(theirs)) | (Value::Set(ours), Value::Set(theirs)) => {
            ours.len() == theirs.len()
        }
        (Value::Map(ours), Value::Map(theirs)) => ours.len() == theirs.len(),
        (ours, theirs) => return ours == theirs,
    };
    nested
        && ours
            .children()
            .zip(theirs.children())
            .all(|(ours, theirs)| same(ours, theirs, names))
}

/// Takes from the session writes in `edits` each value that names a row the
/// run created. The person chose what the page showed, and no row of the
/// server is known to be that. An entry of a list goes, a field becomes
/// absent or gets its default, and any other field keeps the value from
/// before the event. The remaining writes stay.
pub(super) fn forget_rows(plan: &ExecutablePlan, edits: &mut Vec<Staged>, public: &TimedLabel) {
    let mut lost: PlanSet<Id> = created(edits, |key| !in_session(plan, key))
        .keys()
        .map(|key| key.id)
        .collect();
    if lost.is_empty() {
        return;
    }
    // A list of the session can hold an entry that names another entry.
    loop {
        let before = lost.len();
        for edit in edits.iter() {
            if edit.is_session(plan)
                && let RowChange::Create(key, row) = &edit.change
                && row.fields.values().any(|value| names(value, &lost))
            {
                lost.insert(key.id);
            }
        }
        if lost.len() == before {
            break;
        }
    }
    edits.retain_mut(|edit| {
        if !edit.is_session(plan) {
            return true;
        }
        match &mut edit.change {
            RowChange::Create(key, _) | RowChange::Remove(key) => !lost.contains(&key.id),
            RowChange::MoveAfter(key, anchor) => {
                !lost.contains(&key.id) && !lost.contains(&anchor.id)
            }
            RowChange::Set(key, field, value) => {
                if lost.contains(&key.id) {
                    return false;
                }
                if !names(value, &lost) {
                    return true;
                }
                let field = &plan.relations[&key.relation].fields[field];
                let left = match &*value.value {
                    Value::Array(items) => Value::Array(without(items, &lost)),
                    Value::Set(items) => Value::Set(without(items, &lost)),
                    Value::Map(entries) => Value::Map(
                        entries
                            .iter()
                            .filter(|(key, value)| !names(key, &lost) && !names(value, &lost))
                            .cloned()
                            .collect(),
                    ),
                    _ if field.ty.optional => Value::Undefined,
                    _ => {
                        let Some(default) = field.default else {
                            return false;
                        };
                        let default = &plan.constants[default.0 as usize];
                        *value = crate::eval::constant_datum(default, public);
                        return true;
                    }
                };
                *value = Datum::new(left, value.label.clone());
                true
            }
            _ => true,
        }
    });
}

fn without(items: &[Datum], lost: &PlanSet<Id>) -> Vec<Datum> {
    items
        .iter()
        .filter(|item| !names(item, lost))
        .cloned()
        .collect()
}

/// Whether the value holds a reference to one of the rows.
fn names(value: &Datum, rows: &PlanSet<Id>) -> bool {
    match &*value.value {
        Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => {
            rows.contains(&row.id)
        }
        Value::Reference(Reference::Handle(id)) => rows.contains(id),
        _ => value.children().any(|child| names(child, rows)),
    }
}
