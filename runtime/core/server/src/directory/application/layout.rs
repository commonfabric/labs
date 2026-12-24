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
use std::collections::BTreeMap;

/// How a table stores the rows that an event writes.
pub(super) struct Layout {
    pub indexes: Vec<Index>,
    relation: RelationId,
    /// The installed plan and its lock, if its fields are not the writer's.
    later: Option<(Declared, Option<Vec<u8>>)>,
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
                if let Some(plans) = plans
                    && s.other_fields(relation, def).is_some()
                    && let Some(hash) = s.active_plan(relation.lineage)?
                    && let Some(bytes) = s.plan_bytes(hash)?
                    && let Some(plan) = plans.declared_in_snapshot(hash, &bytes)
                    && plan.relations.contains_key(&relation.relation)
                {
                    later = Some((plan, s.source_lock(hash)?));
                }
                Ok(Self {
                    indexes: s.indexes(relation)?,
                    relation: relation.relation,
                    later,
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
    ) -> std::result::Result<&'a RelationDef, ReasonClass> {
        let Some((plan, lock)) = &self.later else {
            return Ok(def);
        };
        let table = &plan.relations[&self.relation];
        let known = |id: &u32| table.fields.contains_key(&FieldId(*id));
        row.fields.retain(|id, _| known(id));
        row.field_labels.retain(|id, _| known(id));
        row.reference_labels.retain(|id, _| known(id));
        let has = |row: &Row, id: u32| {
            def.fields.contains_key(&FieldId(id))
                || row.fields.contains_key(&id)
                || row.field_labels.contains_key(&id)
        };
        let missing = missing_defaults(plan, self.relation, |id| has(row, id))
            .map_err(|_| ReasonClass::Unavailable)?;
        for (id, value, label) in missing {
            // The save has stored this label.
            let class = classes.find_class(&label).ok_or(ReasonClass::Policy)?;
            row.field_labels.insert(id, class);
            if let Some(value) = value {
                row.fields.insert(id, value);
            }
        }
        let mut required = table.fields.iter().filter(|(_, field)| !field.ty.optional);
        if let Some((id, _)) = required.find(|(id, _)| !has(row, id.0)) {
            crate::auth::log_error(
                "Refused event",
                format!(
                    "The instance runs an earlier version of its pattern, and `{}` has no default",
                    field_name(lock.as_deref(), self.relation, *id)
                ),
            );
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
