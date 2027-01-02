//! Decides whether the rows that the server created are those that a run in
//! this browser created, and what becomes of a session value if they are not.

use super::*;
use crate::Reference;
use commonfabric_core_ir::identity::Id;

/// What a run created in the store, with the values it left there. A row that
/// the run removed again has none.
type Created<'a> = PlanTable<&'a crate::RowKey, Option<PlanTable<FieldId, &'a Datum>>>;

fn created<'a>(plan: &ExecutablePlan, edits: &'a [Staged]) -> Created<'a> {
    let mut rows = Created::new();
    for edit in edits.iter().filter(|edit| !edit.is_session(plan)) {
        match &edit.change {
            RowChange::Create(key, row) => {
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

/// Identifiers that a later tab edit could have taken from this run.
pub(super) fn created_ids(plan: &ExecutablePlan, edits: &[Staged]) -> PlanSet<Id> {
    created(plan, edits).keys().map(|key| key.id).collect()
}

/// Whether the run created rows in the store.
pub(super) fn creates(plan: &ExecutablePlan, edits: &[Staged]) -> bool {
    !created(plan, edits).is_empty()
}

/// Whether two runs of one event created the same rows with the same content.
/// The identifier of such a row follows from the event and the place.
pub(super) fn same_rows(plan: &ExecutablePlan, earlier: &[Staged], later: &[Staged]) -> bool {
    let [earlier, later] = [earlier, later].map(|edits| created(plan, edits));
    earlier.len() == later.len()
        && earlier.iter().all(|(key, ours)| {
            let (Some(ours), Some(theirs)) = (ours, later.get(key).and_then(Option::as_ref)) else {
                return ours.is_none() && matches!(later.get(key), Some(None));
            };
            ours.len() == theirs.len()
                && ours
                    .iter()
                    .all(|(field, value)| theirs.get(field).is_some_and(|other| same(value, other)))
        })
}

/// Whether the server created rows where the run created them, and nowhere
/// else. `minted` holds the site and the ordinal of each row of the server.
pub(super) fn same_places(
    plan: &ExecutablePlan,
    edits: &[Staged],
    made: &PlanTable<Id, Creation>,
    minted: &PlanMap<(SiteId, u64), Id>,
) -> bool {
    let left = created(plan, edits);
    // A receipt also names a row that the handler removed again.
    left.len() == minted.len()
        && left.keys().all(|key| {
            made.get(&key.id)
                .is_some_and(|made| minted.contains_key(&(made.site, made.ordinal)))
        })
}

/// Compares two values without their labels. A new connection can number the
/// same labels in another way.
pub(super) fn same(ours: &Datum, theirs: &Datum) -> bool {
    let shape = match (&*ours.value, &*theirs.value) {
        (
            Value::Reference(Reference::Pattern {
                use_id: a,
                bindings: ours,
            }),
            Value::Reference(Reference::Pattern {
                use_id: b,
                bindings: theirs,
            }),
        ) => a == b && ours.keys().eq(theirs.keys()),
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
    shape
        && ours
            .children()
            .zip(theirs.children())
            .all(|(ours, theirs)| same(ours, theirs))
}

/// Takes from `edits` each value that names a row which the run created. The
/// person chose what the run in this browser made, and no row of the server is
/// known to be that. An entry of a list goes, a field becomes absent or gets
/// its default, and any other field keeps the value from before the event. The
/// remaining writes stay.
pub(super) fn forget_rows(
    plan: &ExecutablePlan,
    edits: &mut Vec<Staged>,
    lost: &mut PlanSet<Id>,
    public: &TimedLabel,
) {
    if lost.is_empty() {
        return;
    }
    let required = |key: &crate::RowKey, field: &FieldId| {
        let field = &plan.relations[&key.relation].fields[field];
        !field.ty.optional && field.default.is_none()
    };
    // The fields that keep the value from before the event. An entry of a
    // session list that this event created has no such value.
    let mut kept = PlanTable::new();
    loop {
        let before = lost.len();
        kept.clear();
        for edit in edits.iter().filter(|edit| edit.is_session(plan)) {
            match &edit.change {
                RowChange::Create(key, row) => {
                    for (field, value) in &row.fields {
                        kept.insert((key.clone(), *field), empties(value, lost));
                    }
                }
                RowChange::Set(key, field, value) => {
                    kept.insert((key.clone(), *field), empties(value, lost));
                }
                _ => {}
            }
        }
        kept.retain(|(key, field), empty| *empty && required(key, field));
        for edit in edits.iter() {
            if let RowChange::Create(key, _) = &edit.change
                && kept.keys().any(|(row, _)| row == key)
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
            return !matches!(&edit.change, RowChange::Set(_, _, value) if names(value, lost));
        }
        match &mut edit.change {
            RowChange::Create(key, row) => {
                if lost.contains(&key.id) {
                    return false;
                }
                let relation = &plan.relations[&key.relation];
                for (id, value) in row.fields.iter_mut() {
                    if names(value, lost)
                        && let Some(left) =
                            without_rows(plan, &relation.fields[id], value, lost, public)
                    {
                        *value = left;
                    }
                }
                true
            }
            RowChange::Remove(key) => !lost.contains(&key.id),
            RowChange::MoveAfter(key, anchor) => {
                !lost.contains(&key.id) && !lost.contains(&anchor.id)
            }
            RowChange::Set(key, field, value) => {
                if lost.contains(&key.id) || kept.contains_key(&(key.clone(), *field)) {
                    return false;
                }
                if !names(value, lost) {
                    return true;
                }
                let field = &plan.relations[&key.relation].fields[&*field];
                let left = without_rows(plan, field, value, lost, public);
                let stays = left.is_some();
                if let Some(left) = left {
                    *value = left;
                }
                stays
            }
            _ => true,
        }
    });
}

/// Whether nothing is left of the value of a field without the `lost` rows.
fn empties(value: &Datum, lost: &PlanSet<Id>) -> bool {
    !matches!(&*value.value, Value::Array(_)) && names(value, lost)
}

/// What a field holds without the `lost` rows. A required field without a
/// default has nothing to hold.
pub(super) fn without_rows(
    plan: &ExecutablePlan,
    field: &FieldDef,
    value: &Datum,
    lost: &PlanSet<Id>,
    public: &TimedLabel,
) -> Option<Datum> {
    let left = match &*value.value {
        Value::Array(items) => {
            let items = items.iter().filter(|item| !names(item, lost));
            Value::Array(items.cloned().collect())
        }
        _ if field.ty.optional => Value::Undefined,
        _ => {
            let Constant::Value { value, .. } = &plan.constants[field.default?.0 as usize] else {
                return None;
            };
            return Some(crate::eval::constant_datum(value, public));
        }
    };
    Some(Datum::new(left, value.label.clone()))
}

/// Whether the value refers to one of the rows.
pub(super) fn names(value: &Datum, rows: &PlanSet<Id>) -> bool {
    match &*value.value {
        Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => {
            rows.contains(&row.id)
        }
        Value::Reference(Reference::Handle(id)) => rows.contains(id),
        _ => value.children().any(|child| names(child, rows)),
    }
}
