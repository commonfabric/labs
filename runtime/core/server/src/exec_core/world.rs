//! Materialized execution state local to the single writer thread.

use super::*;
use commonfabric_core_exec::{RowKey, World};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{image, sequencer::RowKey as StoredKey};

#[derive(Default)]
pub struct Worlds {
    entries: BTreeMap<(LineageId, [u8; 32]), Projection>,
    touched: BTreeSet<StoredKey>,
    pub(super) candidates: BTreeMap<RelationId, Vec<image::Slot>>,
    pub(super) targets: BTreeSet<(RelationId, [u8; 32])>,
}

#[derive(Default)]
pub(super) struct Projection {
    pub world: World,
    pub dictionary: LabelDictionary,
    pub classes: BTreeMap<u32, TimedLabel>,
    references: BTreeMap<[u8; 32], RelationId>,
    dirty: BTreeSet<StoredKey>,
    expiry: Option<i64>,
    pub expired: BTreeSet<RelationId>,
    position: Option<commonfabric_core_kernel::MemoPosition>,
}

pub(super) fn load(store: &Store, assets: &PlanAssets) -> HostResult<image::MemoryImage> {
    let mut reader = store.reader()?;
    let mut image = image::MemoryImage::new(reader.read(|s| s.image_positions())?);
    for asset in assets.entries.values() {
        let plan = asset.installed.verified().executable();
        for &r in plan.relations.keys() {
            let mut columns = checked(client::storage_columns(plan, r))?;
            columns.indexes = store.image_indexes(key(plan, r))?;
            let loaded = reader.read(|s| {
                image
                    .accounting()
                    .load_relation_from_snapshot(s, key(plan, r), &columns)
            })?;
            image.install_loaded_relation(loaded, &[])?;
        }
    }
    Ok(image)
}

pub(super) fn rows(
    root: &image::Root,
    plan: &ExecutablePlan,
    p: PrincipalId,
    relations: impl IntoIterator<Item = RelationId>,
) -> HostResult<Vec<ConfirmedRow>> {
    let mut rows = Vec::new();
    for relation in relations {
        let source = root
            .relation(key(plan, relation))
            .ok_or("Unloaded relation")?;
        for slot in source.slots() {
            if let Some(row) = source.row(slot)
                && visible(plan, relation, &row, p)
            {
                rows.push(ConfirmedRow { relation, row });
            }
        }
    }
    Ok(rows)
}

impl Worlds {
    pub(super) fn observe(&mut self, result: &EventOverlay) {
        for k in result
            .upserts
            .iter()
            .map(|(r, row)| (*r, row.id))
            .chain(result.deletes.iter().copied())
        {
            self.touched.insert(k);
            for ((lineage, _), entry) in &mut self.entries {
                if *lineage == k.0.lineage {
                    entry.dirty.insert(k);
                }
            }
        }
    }

    pub(super) fn committed(&mut self) {
        self.touched.clear();
    }

    pub(super) fn project(
        &mut self,
        plan: &ExecutablePlan,
        p: PrincipalId,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        root: &image::Root,
        overlay: Option<&OverlayView>,
    ) -> HostResult<&mut Projection> {
        let entry = self.entries.entry((plan.header.lineage, p.0)).or_default();
        let rebuild = entry.position != Some(policy.position)
            || entry.expiry.is_some_and(|t| t <= policy.time as i64);
        let mut changed = if rebuild {
            *entry = Projection::default();
            entry.dictionary.advance_positions(policy.position)?;
            entry.position = Some(policy.position);
            entry.dirty.extend(
                self.touched
                    .iter()
                    .filter(|(r, _)| r.lineage == plan.header.lineage),
            );
            let mut base = rows(
                root,
                plan,
                p,
                plan.relations
                    .keys()
                    .copied()
                    .filter(|r| !self.candidates.contains_key(r)),
            )?;
            for (&relation, slots) in &self.candidates {
                let source = root
                    .relation(key(plan, relation))
                    .ok_or("Missing candidate source")?;
                for &slot in slots {
                    let row = source.row(slot).ok_or("Missing candidate row")?;
                    if visible(plan, relation, &row, p) {
                        base.push(ConfirmedRow { relation, row });
                    }
                }
            }
            base.into_iter()
                .filter(|r| !entry.dirty.contains(&(key(plan, r.relation), r.row.id)))
                .collect()
        } else {
            Vec::new()
        };
        for (k, id) in std::mem::take(&mut entry.dirty) {
            let row_key = RowKey {
                relation: k.relation,
                id: Id::from_bytes(id),
            };
            entry.references.remove(&id);
            entry.world.rows.remove(&row_key);
            entry.world.row_order.remove(&row_key);
            entry.world.partitions.remove(&row_key);
            entry.world.tombstones.remove(&row_key);
            let current = if self.touched.contains(&(k, id)) {
                overlay
                    .ok_or("Uncommitted view read")?
                    .get(k, &id)?
                    .map(image::Row::from)
            } else {
                let source = root.relation(k).ok_or("Missing loaded relation")?;
                source.slot(&id).and_then(|slot| source.row(slot))
            };
            if let Some(row) = current
                && visible(plan, k.relation, &row, p)
            {
                changed.push(ConfirmedRow {
                    relation: k.relation,
                    row,
                });
            }
        }
        for row in &changed {
            if entry.references.insert(row.row.id, row.relation).is_some() {
                return Err("Duplicate row identity".into());
            }
            if let Some(t) = row.row.expiry {
                if t > policy.time as i64 {
                    entry.expiry = Some(entry.expiry.map_or(t, |old| old.min(t)));
                } else {
                    entry.expired.insert(row.relation);
                }
            }
        }
        for (id, label) in table(labels, policy, &changed)? {
            if let std::collections::btree_map::Entry::Vacant(e) = entry.classes.entry(id) {
                e.insert(entry.dictionary.intern(label)?);
            }
        }
        if rebuild {
            entry.world = checked(client::materialize(
                policy,
                plan,
                changed,
                &mut entry.dictionary,
                &entry.classes,
            ))?;
        } else {
            checked(client::update_rows(
                &mut entry.world,
                policy,
                plan,
                changed,
                &entry.classes,
                &entry.dictionary.public(),
                &entry.references,
            ))?;
        }
        if self.targets.iter().any(|&(relation, id)| {
            !entry.world.rows.contains_key(&RowKey {
                relation,
                id: Id::from_bytes(id),
            })
        }) {
            return Err("Missing reference target".into());
        }
        Ok(entry)
    }
}
