//! Rows of a table that a later plan laid out than the one the instance runs.
//! All instances of a lineage share its tables, and a save gives them the
//! fields and the indexes of the installed plan. An instance that stays on an
//! earlier plan reads and writes these rows with its own fields.

use crate::{
    plans::verified::{Declared, SpacePlans},
    protocol::{ReasonClass, Unsupported},
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{client::ConfirmedRow, upgrade::missing_defaults};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_store::{
    binding::{Error, Reader, Result, Row, Snapshot},
    labels::LabelStore,
    schema::{Index, RelationKey, Value},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

/// The installed plan, if its table for `relation` does not have the fields
/// and the indexes that `def` declares.
pub(super) fn installed_plan(
    plans: &SpacePlans,
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    def: &RelationDef,
) -> Result<Option<(PlanHash, Declared)>> {
    if snapshot.follows(relation, def) {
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
    /// The installed plan, if it lays the table out in another way than the
    /// writer's.
    later: Option<Later>,
}

struct Later {
    plan: Declared,
    /// The version of the table and that of the writer.
    versions: [PlanHash; 2],
    /// The defaults of the fields that the writer lacks, with their labels.
    defaults: Vec<(u32, Option<Value>, FactoredLabel)>,
    /// The other fields that the writer lacks and that a new row needs a value
    /// for.
    unset: Vec<FieldId>,
    /// The writer's fields that the table does not have, with the default that
    /// the writer reads there.
    gone: Vec<(FieldId, Option<Value>)>,
}

impl Later {
    fn load(
        relation: RelationId,
        (hash, plan): (PlanHash, Declared),
        (writer, own): (&ExecutablePlan, PlanHash),
    ) -> Result<Self> {
        let invalid = |_| Error::Format("Invalid default of a field");
        let (table, def) = (&plan.relations[&relation], &writer.relations[&relation]);
        let known = |id| def.fields.contains_key(&FieldId(id));
        let mut defaults = vec![];
        for given in missing_defaults(&plan, relation, known).map_err(invalid)? {
            // A label that depends on the person has no class to give.
            if let Ok(label) = given.label {
                defaults.push((given.field, given.value, label));
            }
        }
        let mut unset = vec![];
        for (&id, field) in &table.fields {
            let set = field.default.is_none() && field.ty.optional
                || defaults.iter().any(|(given, ..)| *given == id.0);
            if !known(id.0) && !set {
                unset.push(id);
            }
        }
        let kept = |id| table.fields.contains_key(&FieldId(id));
        let mut own_defaults = missing_defaults(writer, relation, kept).map_err(invalid)?;
        let mut gone = vec![];
        for &id in def.fields.keys().filter(|id| !kept(id.0)) {
            let default = own_defaults.iter_mut().find(|given| given.field == id.0);
            gone.push((id, default.and_then(|given| given.value.take())));
        }
        Ok(Self {
            plan,
            versions: [hash, own],
            defaults,
            unset,
            gone,
        })
    }
}

impl Layout {
    /// The layout of the table of `relation` for an event of an instance that
    /// runs `writer`. A branch keeps its rows apart from the tables, so it has
    /// no `plans`, and its rows have the indexes that the writer knows.
    pub fn load(
        reader: &mut Reader,
        plans: Option<&SpacePlans>,
        relation: RelationKey,
        writer: (&ExecutablePlan, PlanHash),
    ) -> std::result::Result<Self, ReasonClass> {
        let id = relation.relation;
        reader
            .read(|s| {
                let installed = match plans {
                    Some(plans) => installed_plan(plans, s, relation, &writer.0.relations[&id])?,
                    None => None,
                };
                let mut indexes = s.indexes(relation)?;
                if plans.is_none() {
                    let own = &writer.0.relations[&id].indexes;
                    indexes.retain(|index| {
                        !matches!(index, Index::Declared(id) if !own.contains_key(&SearchIndexId(*id)))
                    });
                }
                Ok(Self {
                    indexes,
                    relation,
                    later: installed
                        .map(|installed| Later::load(id, installed, writer))
                        .transpose()?,
                })
            })
            .map_err(|_| ReasonClass::Invalid)
    }

    /// Completes a row whose own fields the writer has set, and returns the
    /// definition that the table follows. The row keeps the other fields that
    /// it has. Those that it lacks take their default with the confidentiality
    /// of the field, for which `class` gives the number. A value for a field
    /// that the table no longer has is dropped. The log names such a field once,
    /// from the lock that `lock` finds for a version.
    pub fn fit<'a>(
        &'a self,
        def: &'a RelationDef,
        row: &mut Row,
        class: impl Fn(&FactoredLabel) -> std::result::Result<u32, ReasonClass>,
        lock: impl Fn(PlanHash) -> Option<Vec<u8>>,
        reported: &RefCell<BTreeSet<(RelationKey, FieldId)>>,
    ) -> std::result::Result<&'a RelationDef, ReasonClass> {
        let Some(later) = &self.later else {
            return Ok(def);
        };
        let first = |id: FieldId| reported.borrow_mut().insert((self.relation, id));
        let relation = self.relation.relation;
        let name = |version, id| field_name(lock(version).as_deref(), relation, id);
        let [present, own] = later.versions;
        let table = &later.plan.relations[&relation];
        for (id, default) in &later.gone {
            let written = row.fields.get(&id.0);
            if written.is_some_and(|value| default.as_ref() != Some(value)) && first(*id) {
                let name = name(own, *id);
                crate::auth::log_error(
                    "Dropped a value",
                    format!(
                        "The instance runs an earlier version of its pattern, \
                         and the installed one has no `{name}`"
                    ),
                );
            }
        }
        let known = |id: &u32| table.fields.contains_key(&FieldId(*id));
        row.fields.retain(|id, _| known(id));
        row.field_labels.retain(|id, _| known(id));
        row.reference_labels.retain(|id, _| known(id));
        let has = |row: &Row, id| row.fields.contains_key(id) || row.field_labels.contains_key(id);
        for (id, value, label) in &later.defaults {
            if has(row, id) {
                continue;
            }
            row.field_labels.insert(*id, class(label)?);
            if let Some(value) = value {
                row.fields.insert(*id, value.clone());
            }
        }
        if let Some(id) = later.unset.iter().find(|id| !has(row, &id.0)) {
            if first(*id) {
                let name = name(present, *id);
                crate::auth::log_error(
                    "Refused event",
                    format!(
                        "The instance runs an earlier version of its pattern, \
                         and `{name}` has no default for it"
                    ),
                );
            }
            return Err(ReasonClass::Unsupported(Unsupported::Tables));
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

/// Gives rows of the store exactly the fields that `plan` declares. A field that
/// the table no longer has takes its default. Without one, a view shows the rest
/// of the row, and a handler that reads the row whole is refused.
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
        // A row on a branch comes from the log. It can have fields that neither
        // `plan` nor the table has any more.
        let known = |id: &u32| def.fields.contains_key(&FieldId(*id));
        row.fields.retain(|id, _| known(id));
        row.field_labels.retain(|id, _| known(id));
        row.reference_labels.retain(|id, _| known(id));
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
        let has = |id| table.contains(&id) || row.field_labels.contains_key(&id);
        let missing = missing_defaults(plan, relation, has)
            .map_err(|_| Error::Format("Invalid default of an earlier plan"))?;
        for given in missing {
            let label = given.label.ok();
            let Some(class) = label.and_then(|label| classes.find_class(&label)) else {
                continue;
            };
            row.field_labels.insert(given.field, class);
            if let Some(value) = given.value {
                row.fields.insert(given.field, value);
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
    use commonfabric_core_store::binding::Store;

    const OTHER: FieldId = FieldId(99);

    /// The fixture's plan with another required field that has no default.
    fn with_field() -> ExecutablePlan {
        let mut plan = fixture();
        let def = plan.relations.get_mut(&REL).unwrap();
        let mut field = def.fields[&KEY].clone();
        field.ty.optional = false;
        field.default = None;
        def.fields.insert(OTHER, field);
        plan
    }

    /// The layout of the table of `installed` for a writer on another plan.
    fn layout(installed: &ExecutablePlan, writer: &ExecutablePlan) -> Layout {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        store.install_plan(installed).unwrap();
        let key = RelationKey {
            lineage: installed.header.lineage,
            relation: REL,
        };
        let mut reader = store.reader().unwrap();
        let plans = SpacePlans::default();
        let own = PlanHash([0; 32]);
        Layout::load(&mut reader, Some(&plans), key, (writer, own)).unwrap()
    }

    fn class(label: &FactoredLabel) -> std::result::Result<u32, ReasonClass> {
        panic!("{label:?}")
    }

    #[test]
    fn a_historical_row_loses_a_retired_field_and_its_labels_even_when_the_table_matches() {
        let plan = fixture();
        let mut store = Store::open_in_memory().unwrap();
        store.install_plan(&plan).unwrap();
        let classes = LabelStore::open(&store).unwrap();
        let mut row = commonfabric_core_store::image::Row::default();
        row.fields.insert(KEY.0, Value::Int(7));
        row.field_labels.insert(KEY.0, 1);
        let expected = row.clone();
        row.fields.insert(OTHER.0, Value::Ref([3; 32]));
        row.field_labels.insert(OTHER.0, 2);
        row.reference_labels.insert(OTHER.0, Default::default());
        let mut rows = [ConfirmedRow { relation: REL, row }];
        store
            .read(|s| fit_earlier_plan(&plan, s, &classes, &mut rows))
            .unwrap();
        assert_eq!(rows[0].row, expected);
    }

    #[test]
    fn a_value_for_a_removed_field_is_dropped_by_name() {
        let earlier = with_field();
        let layout = layout(&fixture(), &earlier);
        let def = &earlier.relations[&REL];
        let reported = RefCell::default();
        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        let mut row = empty([1; 32], [2; 32], 0, &layout.indexes);
        layout
            .fit(def, &mut row, class, |_| None, &reported)
            .unwrap();
        assert!(crate::auth::LOGGED.with_borrow(Vec::is_empty));
        for _ in 0..2 {
            row.fields.insert(OTHER.0, Value::Int(7));
            layout
                .fit(def, &mut row, class, |_| None, &reported)
                .unwrap();
            assert!(!row.fields.contains_key(&OTHER.0));
        }
        // The log names the field once, however often a client writes to it.
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("`field 99 of relation"), "{lines:?}");
    }

    /// A migration can give the rows that exist a value for such a field.
    #[test]
    fn a_new_row_without_a_value_for_a_later_field_is_refused_by_name() {
        let earlier = fixture();
        let layout = layout(&with_field(), &earlier);
        let def = &earlier.relations[&REL];
        let mut row = empty([1; 32], [2; 32], 0, &layout.indexes);
        let mut converted = row.clone();
        converted.fields.insert(OTHER.0, Value::Int(7));
        let reported = RefCell::default();
        let table = layout.fit(def, &mut converted, class, |_| None, &reported);
        let table = table.unwrap();
        assert!(table.fields.contains_key(&OTHER));
        assert_eq!(converted.fields[&OTHER.0], Value::Int(7));

        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        for _ in 0..2 {
            let refused = layout.fit(def, &mut row, class, |_| None, &reported);
            let expected = ReasonClass::Unsupported(Unsupported::Tables);
            assert_eq!(refused.unwrap_err(), expected);
        }
        // The log names the field once, however often a client tries.
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("`field 99 of relation"), "{lines:?}");
    }
}
