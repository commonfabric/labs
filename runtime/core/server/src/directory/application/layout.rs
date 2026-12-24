//! Rows of a table that a later plan laid out than the one the instance runs.
//! All instances of a lineage share its tables, and a save gives them the
//! fields of the installed plan. An instance that stays on an earlier plan
//! reads and writes these rows with its own fields.

use crate::{
    plans::verified::{Declared, SpacePlans},
    protocol::ReasonClass,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{client::ConfirmedRow, upgrade::missing_defaults};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{
    binding::{Error, Reader, Result, Row, Snapshot},
    labels::LabelStore,
    schema::{Index, RelationKey},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

/// The installed plan, if its table for `relation` does not have the fields
/// that `def` declares.
pub(super) fn installed_plan(
    plans: &SpacePlans,
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    def: &RelationDef,
) -> Result<Option<(PlanHash, Declared)>> {
    if snapshot.other_fields(relation, def).is_none() {
        return Ok(None);
    }
    let Some(hash) = snapshot.active_plan(relation.lineage)? else {
        return Ok(None);
    };
    let Some(bytes) = snapshot.plan_bytes(hash)? else {
        return Ok(None);
    };
    Ok(plans
        .declared_in_snapshot(hash, &bytes)
        .filter(|plan| plan.relations.contains_key(&relation.relation))
        .map(|plan| (hash, plan)))
}

/// How a table stores the rows that an event writes.
pub(super) struct Layout {
    pub indexes: Vec<Index>,
    relation: RelationKey,
    /// The installed plan, if its fields are not the writer's.
    later: Option<Declared>,
    /// The fields that the writer lacks and that a new row needs a value for,
    /// with their names.
    unset: Vec<(FieldId, String)>,
}

impl Layout {
    /// A branch keeps its rows apart from the tables, so it has no `plans`.
    pub fn load(
        reader: &mut Reader,
        plans: Option<&SpacePlans>,
        relation: RelationKey,
        def: &RelationDef,
    ) -> std::result::Result<Self, ReasonClass> {
        reader
            .read(|s| {
                let mut later = None;
                let mut unset = vec![];
                if let Some(plans) = plans
                    && let Some((hash, plan)) = installed_plan(plans, s, relation, def)?
                {
                    for (&id, field) in &plan.relations[&relation.relation].fields {
                        let known = def.fields.contains_key(&id);
                        if !(known || field.ty.optional || field.default.is_some()) {
                            let lock = s.source_lock(hash)?;
                            let name = field_name(lock.as_deref(), relation.relation, id);
                            unset.push((id, name));
                        }
                    }
                    later = Some(plan);
                }
                Ok(Self {
                    indexes: s.indexes(relation)?,
                    relation,
                    later,
                    unset,
                })
            })
            .map_err(|_| ReasonClass::Invalid)
    }

    /// Completes a row whose own fields the writer has set, and returns the
    /// definition that the table follows. The row keeps the other fields that
    /// it has. Those that it lacks take their default with the label of the
    /// field, as in the rows that the save converted.
    pub fn fit<'a>(
        &'a self,
        def: &'a RelationDef,
        row: &mut Row,
        classes: &LabelStore,
        reported: &RefCell<BTreeSet<(RelationKey, FieldId)>>,
    ) -> std::result::Result<&'a RelationDef, ReasonClass> {
        let Some(plan) = &self.later else {
            return Ok(def);
        };
        let table = &plan.relations[&self.relation.relation];
        let known = |id: &u32| table.fields.contains_key(&FieldId(*id));
        row.fields.retain(|id, _| known(id));
        row.field_labels.retain(|id, _| known(id));
        row.reference_labels.retain(|id, _| known(id));
        let has = |row: &Row, id: u32| {
            def.fields.contains_key(&FieldId(id))
                || row.fields.contains_key(&id)
                || row.field_labels.contains_key(&id)
        };
        let missing = missing_defaults(plan, self.relation.relation, |id| has(row, id))
            .map_err(|_| ReasonClass::Unavailable)?;
        for (id, value, label) in missing {
            // The save has stored this label.
            let class = classes.find_class(&label).ok_or(ReasonClass::Policy)?;
            row.field_labels.insert(id, class);
            if let Some(value) = value {
                row.fields.insert(id, value);
            }
        }
        if let Some((id, name)) = self.unset.iter().find(|(id, _)| !has(row, id.0)) {
            if reported.borrow_mut().insert((self.relation, *id)) {
                crate::auth::log_error(
                    "Refused event",
                    format!(
                        "The instance runs an earlier version of its pattern, \
                         and `{name}` has no default"
                    ),
                );
            }
            return Err(ReasonClass::Unavailable);
        }
        Ok(table)
    }
}

fn field_name(lock: Option<&[u8]>, relation: RelationId, field: FieldId) -> String {
    let name = || {
        let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
        let mut names = lock.relations.active.iter();
        let (list, _) = names.find(|(_, id)| **id == relation.0)?;
        let fields = &lock.fields.get(&relation.0)?.active;
        let (name, _) = fields.iter().find(|(_, id)| **id == field.0)?;
        Some(format!("{list}.{name}"))
    };
    name().unwrap_or_else(|| format!("field {} of relation {}", field.0, relation.0))
}

/// Gives rows of the store the fields that `plan` declares. A field that the
/// table no longer has takes its default. Without one, only a read of that
/// field fails.
pub(super) fn fit_earlier_plan(
    plan: &ExecutablePlan,
    snapshot: &Snapshot<'_>,
    classes: &LabelStore,
    rows: &mut [ConfirmedRow],
) -> Result<()> {
    let mut tables = BTreeMap::new();
    for ConfirmedRow { relation, row } in rows {
        let relation = *relation;
        let def = &plan.relations[&relation];
        let table = tables.entry(relation).or_insert_with(|| {
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            snapshot.other_fields(key, def)
        });
        let Some(table) = table else {
            continue;
        };
        let known = |id: &u32| def.fields.contains_key(&FieldId(*id));
        row.fields.retain(|id, _| known(id));
        row.field_labels.retain(|id, _| known(id));
        row.reference_labels.retain(|id, _| known(id));
        let has = |id| table.contains(&id) || row.field_labels.contains_key(&id);
        let missing = missing_defaults(plan, relation, has)
            .map_err(|_| Error::Format("Invalid default of an earlier plan"))?;
        for (id, value, label) in missing {
            let Some(class) = classes.find_class(&label) else {
                continue;
            };
            row.field_labels.insert(id, class);
            if let Some(value) = value {
                row.fields.insert(id, value);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec_core::{
        empty,
        fixture::{KEY, REL, fixture},
    };
    use commonfabric_core_store::{binding::Store, schema::Value};

    /// A migration can give the rows that exist a value for such a field.
    #[test]
    fn a_new_row_without_a_value_for_a_later_field_is_refused_by_name() {
        const LATER: FieldId = FieldId(99);
        let earlier = fixture();
        let mut plan = fixture();
        let def = plan.relations.get_mut(&REL).unwrap();
        let mut field = def.fields[&KEY].clone();
        field.ty.optional = false;
        field.default = None;
        def.fields.insert(LATER, field);
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("space")).unwrap();
        store.install_plan(&plan).unwrap();
        let classes = LabelStore::open(&store).unwrap();
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation: REL,
        };
        let mut reader = store.reader().unwrap();
        let def = &earlier.relations[&REL];
        let layout = Layout::load(&mut reader, Some(&SpacePlans::default()), key, def).unwrap();
        let mut row = empty([1; 32], [2; 32], 0, &layout.indexes);
        let mut converted = row.clone();
        converted.fields.insert(LATER.0, Value::Int(7));
        let reported = RefCell::default();
        let table = layout.fit(def, &mut converted, &classes, &reported);
        let table = table.unwrap();
        assert!(table.fields.contains_key(&LATER));
        assert_eq!(converted.fields[&LATER.0], Value::Int(7));

        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        for _ in 0..2 {
            let refused = layout.fit(def, &mut row, &classes, &reported);
            assert_eq!(refused.unwrap_err(), ReasonClass::Unavailable);
        }
        // The log names the field once, however often a client tries.
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("`field 99 of relation"), "{lines:?}");
    }
}
