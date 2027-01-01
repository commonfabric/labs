//! Copies the rows of a save's changed relations before its installation. One
//! transaction has a frame ceiling, and a table can hold any number of rows.

use super::*;
use crate::labels::LabelStore;

/// A save that changes no more rows than this commits in one transaction. Very
/// wide rows can still pass the frame ceiling, which refuses the save.
const ROWS_IN_ONE_COMMIT: usize = 64;
const ROWS_PER_TURN: u32 = 128;
// Deleting a row changes a leaf of every index, under a lower ceiling.
const ROWS_PER_RECLAIM: u32 = 32;

/// The stored and the next schema of each relation whose rows a save rewrites.
type Rewrites = BTreeMap<RelationId, (Schema, Schema)>;

impl Store {
    /// Fills a private table for each changed relation of the plans, which one
    /// transaction installs. Returns `None` for a plan whose rows that
    /// transaction can change itself.
    pub(super) fn stage_source(
        &mut self,
        plans: &[&ExecutablePlan],
    ) -> Result<Vec<Option<ReleaseMigration>>> {
        // A stopped attempt or a failed cleanup can leave tables behind. The
        // abandoned ones also record each later write.
        if let Some(root) = plans.first() {
            self.reclaim_source(root.header.lineage)?;
        }
        let mut seen = BTreeSet::new();
        let mut rows = 0;
        let mut rewrites = Vec::with_capacity(plans.len());
        for plan in plans {
            let (changed, count) = self.source_rewrites(plan, &seen)?;
            seen.extend(plan.relations.keys().copied());
            rows += count;
            rewrites.push(changed);
        }
        plans
            .iter()
            .zip(rewrites)
            .map(|(plan, changed)| {
                if changed.is_empty() || rows <= ROWS_IN_ONE_COMMIT {
                    return Ok(None);
                }
                self.stage_plan(plan, &changed).map(Some)
            })
            .collect()
    }

    fn stage_plan(
        &mut self,
        plan: &ExecutablePlan,
        changed: &BTreeMap<RelationId, (Schema, Schema)>,
    ) -> Result<ReleaseMigration> {
        let work = changed.keys().map(|&r| (r, BTreeSet::from([r]))).collect();
        let mut stage = ReleaseMigration::begin(self, plan, work)?;
        let invalid = |_| Error::Format("Cannot load label dictionary");
        let mut labels = LabelStore::open(self).map_err(invalid)?;
        let mut limit = ROWS_PER_TURN;
        loop {
            let mut interned = false;
            let turn = stage.turn_with_labels(self, limit, |relation, mut inputs, _, added| {
                let mut row = inputs
                    .remove(&relation)
                    .ok_or(Error::Format("Missing migration input"))?;
                let (previous, schema) = &changed[&relation];
                let def = &plan.relations[&relation];
                convert_row(previous, schema, &mut row, |index, row| {
                    let class = index_class(&labels, added, def, index, row)?;
                    interned |= !added.is_empty();
                    Ok(class)
                })?;
                Ok(row)
            });
            match turn {
                Ok(true) => return Ok(stage),
                Ok(false) if interned => labels = LabelStore::open(self).map_err(invalid)?,
                Ok(false) => {}
                Err(Error::WalBudgetExceeded) if limit > 1 => limit /= 2,
                Err(error) => return Err(error),
            }
        }
    }

    /// Deletes replaced and abandoned tables in small commits. No other writer
    /// runs between them, so the whole space waits until this returns.
    pub(super) fn reclaim_source(&mut self, lineage: LineageId) -> Result<()> {
        while self.reclaim_release(lineage, ROWS_PER_RECLAIM)? {}
        Ok(())
    }

    /// The relations whose rows or window indexes the installation would write
    /// again, with the number of their rows up to the limit of one commit. A
    /// change that the installation refuses is left for it to report. A list
    /// that one pattern passes to another is in both plans, and `seen` names it.
    fn source_rewrites(
        &self,
        plan: &ExecutablePlan,
        seen: &BTreeSet<RelationId>,
    ) -> Result<(Rewrites, usize)> {
        let db = &self.db;
        let mut changed = BTreeMap::new();
        let mut rows = 0;
        for (relation, mut schema) in Schema::derive(plan).map_err(Error::Format)? {
            if seen.contains(&relation) {
                continue;
            }
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            let Some(previous) = self.catalog.schemas.get(&key) else {
                continue;
            };
            schema.generation = previous.generation;
            schema.layout = previous.layout;
            if self.catalog.aggregates.contains_key(&key)
                || check_retained_fields(previous, &schema, true).is_err()
                || columns::lacks_default(plan, relation, previous, &schema)
                || columns::adds_in_place(plan, relation, previous, &schema) && *previous != schema
                || *previous == schema
                    && rows::uncovered_windows(db, plan, key, &schema)?.is_empty()
            {
                continue;
            }
            rows += db.query(
                &format!(
                    "SELECT count(*) FROM (SELECT 1 FROM {} LIMIT ?)",
                    previous.table(key)
                ),
                [ROWS_IN_ONE_COMMIT + 1],
                |r| r.get::<_, usize>(0),
            )?[0];
            changed.insert(relation, (previous.clone(), schema));
        }
        Ok((changed, rows))
    }
}

/// Finds the class of an index entry, or numbers a new one for this page.
fn index_class(
    labels: &LabelStore,
    added: &mut Vec<(u32, commonfabric_core_kernel::FactoredLabel)>,
    def: &commonfabric_core_ir::plan::RelationDef,
    index: Index,
    row: &Row,
) -> Result<crate::LabelClassId> {
    let public = commonfabric_core_kernel::FactoredLabel::default();
    if row
        .index_label(def, index, |id| (id == 0).then_some(&public))
        .is_some()
    {
        return Ok(0);
    }
    let shape = row
        .index_label(def, index, |id| labels.class_shape(id))
        .ok_or(Error::Format("Unknown index label class"))?;
    if let Some(id) = labels.find_class(&shape) {
        return Ok(id);
    }
    if let Some((id, _)) = added.iter().find(|(_, known)| *known == shape) {
        return Ok(*id);
    }
    let id = labels
        .next_class(added.len())
        .map_err(|_| Error::Format("Invalid index visibility label"))?;
    added.push((id, shape));
    Ok(id)
}
