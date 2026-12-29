//! References whose row was removed read as absent (DATA-15).

use super::{ConfirmedRow, TabValues};
use crate::{
    Datum, Reference, Refusal, RowKey, Value, World,
    eval::Evaluator,
    runtime::{RowTable, Versioned},
};
use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldId, FieldType, FieldUse, RefKind, RelationId, Scope, TypeDef, TypeId,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::schema::Value as Stored;
use std::{collections::BTreeSet, rc::Rc};

/// Marks each reference for which `gone` is true, before the row is decoded or
/// sent, so that every reader of the row finds the same value. `gone` gets the
/// type of the row and its identifier. It must be true only if all the relations
/// of that type were read and none has the row for this reader. A row that was
/// not loaded is not an absent one. The decoder refuses such a reference. An
/// error of `gone` ends the read, because it says neither.
pub fn mark_gone<E>(
    plan: &ExecutablePlan,
    entry: &mut ConfirmedRow,
    mut gone: impl FnMut(TypeId, &[u8; 32]) -> Result<bool, E>,
) -> Result<(), E> {
    let Some(definition) = plan.relations.get(&entry.relation) else {
        return Ok(());
    };
    let mut mark = |row_type, value: &mut Stored| {
        if let Stored::Ref(id) = *value
            && gone(row_type, &id)?
        {
            *value = Stored::Opaque(id.to_vec());
        }
        Ok(())
    };
    for (id, value) in entry.row.fields.iter_mut() {
        if let Some(field) = definition.fields.get(&FieldId(*id)) {
            references(plan, field.ty.ty, value, &mut mark)?;
        }
    }
    Ok(())
}

/// Visits each value whose type is a reference to a row or to a field of one, with
/// the type of the row. A value of another type can have the same bytes as a mark.
fn references<E>(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &mut Stored,
    visit: &mut impl FnMut(TypeId, &mut Stored) -> Result<(), E>,
) -> Result<(), E> {
    match (plan.types.get(ty.0 as usize), value) {
        (Some(TypeDef::Optional { value: ty }), value) => {
            return references(plan, *ty, value, visit);
        }
        (
            Some(TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::FieldRef { row_type, .. },
            }),
            value,
        ) => return visit(*row_type, value),
        (Some(TypeDef::Array { element }), Stored::Array(items)) => {
            for item in items.iter_mut().flatten() {
                references(plan, *element, item, visit)?;
            }
        }
        (Some(TypeDef::Record { fields }), Stored::Record(values)) => {
            for (id, value) in values.iter_mut() {
                if let Some(field) = fields.get(id) {
                    references(plan, field.ty, value, visit)?;
                }
            }
        }
        (Some(TypeDef::Union { cases }), Stored::Union(tag, Some(payload))) => {
            if let Some(ty) = cases.get(tag) {
                references(plan, *ty, payload, visit)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Adds the rows that a stored value names to `marked` if `mark_gone` marked them,
/// and else takes them out of `gone`, because the host sends the value again if the
/// reader has the row again.
pub(super) fn marked(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &mut Stored,
    marked: &mut BTreeSet<[u8; 32]>,
    gone: &mut Versioned<RowTable<()>>,
) -> Result<(), Refusal> {
    references(plan, ty, value, &mut |row_type, value| {
        match value {
            Stored::Opaque(id) => {
                let id = id
                    .as_slice()
                    .try_into()
                    .map_err(|_| Refusal::InvalidInput)?;
                marked.insert(id);
            }
            Stored::Ref(id) if !gone.is_empty() => {
                let relation = relation(plan, row_type).ok_or(Refusal::InvalidInput)?;
                let id = commonfabric_core_ir::identity::Id::from_bytes(*id);
                let key = RowKey { relation, id };
                if gone.contains_key(&key) {
                    gone.remove(&key);
                }
            }
            _ => {}
        }
        Ok(())
    })
}

/// Whether a field of a tab can name a row of a list, such as the one that a person
/// chose.
pub fn is_choice(plan: &ExecutablePlan, field: &FieldUse) -> bool {
    let relation = &plan.relations[&field.relation];
    relation.scope == Scope::PerSession
        && !relations_named_by(plan, vec![relation.fields[&field.field].ty.ty]).is_empty()
}

/// The relations whose rows a value of one of the types names itself.
pub fn relations_named_by(plan: &ExecutablePlan, mut work: Vec<TypeId>) -> BTreeSet<RelationId> {
    let (mut seen, mut types) = (BTreeSet::new(), BTreeSet::new());
    while let Some(ty) = work.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match plan.types.get(ty.0 as usize) {
            Some(TypeDef::Optional { value } | TypeDef::Array { element: value }) => {
                work.push(*value)
            }
            Some(TypeDef::Union { cases }) => work.extend(cases.values()),
            Some(TypeDef::Record { fields }) => work.extend(fields.values().map(|f| f.ty)),
            Some(TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::FieldRef { row_type, .. },
            }) => {
                types.insert(*row_type);
            }
            _ => {}
        }
    }
    let named = plan.relations.iter();
    named
        .filter(|(_, def)| types.contains(&def.row_type))
        .map(|(&id, _)| id)
        .collect()
}

/// The relation under which a reference without a row is kept.
pub(super) fn relation(plan: &ExecutablePlan, ty: TypeId) -> Option<RelationId> {
    let mut relations = plan.relations.iter();
    relations
        .find(|(_, def)| def.row_type == ty)
        .map(|(&id, _)| id)
}

/// Makes each reference absent for which `gone` is true, and returns whether
/// there was one. An optional value is undefined then, and a list leaves the
/// element out. A required value has no form for that. It keeps the reference,
/// so that it still equals no other one, and `kept` gets its row.
pub(super) fn forget(
    plan: &ExecutablePlan,
    ty: &FieldType,
    value: &mut Datum,
    gone: &mut impl FnMut(&RowKey) -> bool,
    kept: &mut RowTable<()>,
) -> bool {
    let mut walk = Walk {
        plan,
        gone,
        kept,
        found: false,
    };
    walk.optional(ty.ty, ty.optional, value);
    walk.found
}

struct Walk<'a, F> {
    plan: &'a ExecutablePlan,
    gone: &'a mut F,
    kept: &'a mut RowTable<()>,
    found: bool,
}

impl<F: FnMut(&RowKey) -> bool> Walk<'_, F> {
    fn optional(&mut self, ty: TypeId, optional: bool, value: &mut Datum) {
        if self.absent(ty, optional, value) {
            value.value = Rc::new(Value::Undefined);
        }
    }

    /// Whether the value names a removed row and can be left out.
    fn absent(&mut self, ty: TypeId, optional: bool, value: &mut Datum) -> bool {
        let Some(definition) = self.plan.types.get(ty.0 as usize) else {
            return false;
        };
        if let TypeDef::Optional { value: ty } = definition {
            return self.absent(*ty, true, value);
        }
        if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) =
            &*value.value
        {
            if !(self.gone)(key) {
                return false;
            }
            self.found = true;
            if !optional {
                self.kept.insert(key.clone(), ());
            }
            return optional;
        }
        if !matches!(
            (definition, &*value.value),
            (_, Value::Some(_))
                | (TypeDef::Array { .. }, Value::Array(_))
                | (TypeDef::Record { .. }, Value::Record(_))
                | (TypeDef::Union { .. }, Value::Union { .. })
        ) {
            return false;
        }
        match (definition, Rc::make_mut(&mut value.value)) {
            (_, Value::Some(inner)) => return self.absent(ty, true, inner),
            (TypeDef::Array { element }, Value::Array(items)) => {
                let hole = self.plan.types.get(element.0 as usize);
                if matches!(hole, Some(TypeDef::Optional { .. })) {
                    for item in items {
                        self.optional(*element, true, item);
                    }
                } else {
                    items.retain_mut(|item| !self.absent(*element, true, item));
                }
            }
            (TypeDef::Record { fields }, Value::Record(values)) => {
                for (id, value) in values.iter_mut() {
                    if let Some(field) = fields.get(id) {
                        self.optional(field.ty, field.optional, value);
                    }
                }
            }
            (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
                if let Some(ty) = cases.get(tag) {
                    self.optional(*ty, false, payload);
                }
            }
            _ => {}
        }
        false
    }
}

/// Applies DATA-15 to a value that a tab holds. `gone` must be true only for a
/// row that was looked for and that the reader may not name, also if the reason
/// is its label (DATA-61). If it cannot say, the whole read fails. `kept` gets the
/// rows that required fields name.
pub fn forget_gone(
    plan: &ExecutablePlan,
    ty: &FieldType,
    value: &mut Datum,
    mut gone: impl FnMut(&RowKey, &mut LabelDictionary) -> Result<bool, Refusal>,
    kept: &mut RowTable<()>,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    if !super::refers_to_row(value) {
        return Ok(());
    }
    let label = super::views::joined(value, labels)?;
    // The tab knows which rows its own lists have.
    let mut failed = None;
    let mut shared = |key: &RowKey| {
        let relation = plan.relations.get(&key.relation);
        relation.is_some_and(|def| def.scope != Scope::PerSession)
            && gone(key, labels).unwrap_or_else(|error| {
                failed = Some(error);
                false
            })
    };
    let found = forget(plan, ty, value, &mut shared, kept);
    if let Some(error) = failed {
        return Err(error);
    }
    if found {
        // What is absent now depends on the label of each part.
        value.label = labels.intern(label).map_err(|_| Refusal::Refused)?;
    }
    Ok(())
}

/// Applies DATA-15 to what a tab selected, before the browser draws. Returns nothing
/// if each selected row is there. The browser draws a view that reads a selection
/// only if the server sent it every list whose rows the selection can name. A view
/// that the server drew does not read these values.
pub(super) fn forget_selected(
    evaluator: &Evaluator,
    labels: &mut LabelDictionary,
) -> Result<Option<World>, Refusal> {
    let plan = evaluator.plan().executable();
    let mut kept = RowTable::default();
    let mut changed = vec![];
    for (key, row) in &evaluator.world.rows {
        let Some(relation) = plan.relations.get(&key.relation) else {
            continue;
        };
        if relation.scope != Scope::PerSession {
            continue;
        }
        for (&field, value) in &row.fields {
            let Some(definition) = relation.fields.get(&field) else {
                continue;
            };
            let mut found = value.clone();
            let gone =
                |key: &RowKey, labels: &mut LabelDictionary| Ok(!evaluator.has_row(key, labels)?);
            forget_gone(plan, &definition.ty, &mut found, gone, &mut kept, labels)?;
            if found != *value {
                changed.push((key.clone(), field, found));
            }
        }
    }
    if changed.is_empty() && kept.is_empty() {
        return Ok(None);
    }
    let mut world = evaluator.world.clone();
    for (key, field, value) in changed {
        if let Some(row) = world.rows.get_mut(&key) {
            row.fields.insert(field, value);
        }
    }
    for key in kept.keys() {
        world.gone.insert(key.clone(), ());
    }
    Ok(Some(world))
}

impl TabValues {
    /// Applies DATA-15 to the values that came with an event. `looked_for` says
    /// whether the evaluator's world would have the row if there was one.
    pub fn forget_gone(
        &mut self,
        evaluator: &Evaluator,
        looked_for: impl Fn(&RowKey) -> bool,
        labels: &mut LabelDictionary,
    ) -> Result<RowTable<()>, Refusal> {
        let plan = evaluator.plan().executable();
        let mut kept = RowTable::default();
        let own = self.fields.iter_mut();
        let own = own.map(|((row, field), value)| (row.relation, *field, value));
        let listed = self.lists.iter_mut().flat_map(|(&relation, rows)| {
            let fields = rows.iter_mut().flat_map(|row| row.fields.iter_mut());
            fields.map(move |(&field, value)| (relation, field, value))
        });
        for (relation, field, value) in own.chain(listed) {
            let ty = &plan.relations[&relation].fields[&field].ty;
            let gone = |key: &RowKey, labels: &mut LabelDictionary| {
                Ok(looked_for(key) && !evaluator.has_row(key, labels)?)
            };
            forget_gone(plan, ty, value, gone, &mut kept, labels)?;
        }
        Ok(kept)
    }
}
