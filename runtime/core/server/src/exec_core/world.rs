//! Materialized execution state local to the single writer thread.

use super::*;
use commonfabric_core_exec::{RowKey, World, runtime::Destination};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{image, sequencer::RowKey as StoredKey};

#[derive(Default)]
pub struct Worlds {
    entries: BTreeMap<(LineageId, [u8; 32]), Projection>,
    touched: BTreeSet<StoredKey>,
}

#[derive(Default)]
pub(super) struct Projection {
    pub world: World,
    pub dictionary: LabelDictionary,
    pub classes: BTreeMap<u32, TimedLabel>,
    loaded: BTreeSet<RelationId>,
    references: BTreeMap<[u8; 32], RelationId>,
    dirty: BTreeSet<StoredKey>,
    expiry: Option<i64>,
    pub expired: BTreeSet<RelationId>,
    head: (u64, u64),
    position: Option<commonfabric_core_kernel::MemoPosition>,
}

pub(super) fn load(store: &Store) -> HostResult<MemoryImage> {
    Ok(MemoryImage::new(
        store.reader()?.read(|s| s.image_positions())?,
    ))
}

/// Promotes only relations required by the verified read or write set.
pub(super) fn promote(
    image: &mut MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    mut relations: BTreeSet<RelationId>,
) -> HostResult<()> {
    demand::include_targets(plan, &mut relations);
    relations.retain(|&r| image.sequenced().relation(key(plan, r)).is_none());
    if relations.is_empty() {
        return Ok(());
    }
    let mut reader = store.reader()?;
    for r in relations {
        let mut columns = checked(client::storage_columns(plan, r))?;
        columns.indexes = store.image_indexes(key(plan, r))?;
        let loaded = reader.read(|s| {
            image
                .accounting()
                .load_relation_from_snapshot(s, key(plan, r), &columns)
        })?;
        image.install_loaded_relation(loaded, &[])?;
    }
    Ok(())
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

/// Binds the default write ceiling to the declared collection floor
/// (PLAN-87). Explicit ceilings and integrity requirements stay in force.
fn bind_collection_floors(plan: &ExecutablePlan, world: &mut World) {
    for (destination, policy) in &mut world.destinations {
        let (relation, floor) = match *destination {
            Destination::Membership(r) => (r, &world.existence[&r]),
            Destination::Field(r, f) if plan.relations[&r].fields[&f].write_ceiling.is_none() => {
                (r, &world.field_labels[&(r, f)])
            }
            _ => continue,
        };
        let declared = &plan.relations[&relation].policies;
        if declared.write_ceiling.is_none()
            && declared.existence.is_some()
            && declared.existence == declared.declared_floor
        {
            policy.ceiling = floor.clone();
        }
    }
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

    pub(super) fn committed(&mut self, generation: u64, batch: u64) {
        // Entries with a contiguous edit stream only need the observed rows.
        self.entries.retain(|_, entry| {
            if entry.head.0 != generation || entry.head.1.checked_add(1) != Some(batch) {
                return false;
            }
            entry.head = (generation, batch);
            true
        });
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
        let cache_key = (plan.header.lineage, p.0);
        if self.entries.len() >= 8 && !self.entries.contains_key(&cache_key) {
            self.entries.pop_first();
        }
        let loaded = plan
            .relations
            .keys()
            .copied()
            .filter(|&r| root.relation(key(plan, r)).is_some())
            .collect::<BTreeSet<_>>();
        let entry = self.entries.entry(cache_key).or_default();
        let head = (root.positions().generation, root.positions().batch);
        let rebuild = entry.head != head
            || entry.loaded != loaded
            || entry.position != Some(policy.position)
            || entry.expiry.is_some_and(|t| t <= policy.time as i64);
        let mut changed = if rebuild {
            *entry = Projection::default();
            entry.dictionary.advance_positions(policy.position)?;
            entry.position = Some(policy.position);
            entry.head = head;
            entry.dirty.extend(
                self.touched
                    .iter()
                    .filter(|(r, _)| r.lineage == plan.header.lineage),
            );
            entry.loaded = loaded;
            let base = rows(root, plan, p, entry.loaded.iter().copied())?;
            base.into_iter()
                .filter(|r| !entry.dirty.contains(&(key(plan, r.relation), r.row.id)))
                .collect()
        } else {
            Vec::new()
        };
        for (k, id) in std::mem::take(&mut entry.dirty) {
            if !entry.loaded.contains(&k.relation) {
                continue;
            }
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
            bind_collection_floors(plan, &mut entry.world);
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
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projections_survive_contiguous_turns_and_invalidate_on_position_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let plan = fixture::fixture();
        let mut cache = Worlds::default();
        let at = |batch| {
            MemoryImage::new(image::Positions {
                generation: 1,
                batch,
                ..Default::default()
            })
        };
        let p = PrincipalId([9; 32]);
        let first = cache
            .project(&plan, p, &policy, &labels, at(1).sequenced(), None)
            .unwrap();
        first.classes.insert(42, first.dictionary.public());
        cache.committed(1, 2);
        let next = cache
            .project(&plan, p, &policy, &labels, at(2).sequenced(), None)
            .unwrap();
        assert!(next.classes.contains_key(&42));
        let after_gap = cache
            .project(&plan, p, &policy, &labels, at(4).sequenced(), None)
            .unwrap();
        assert!(!after_gap.classes.contains_key(&42));
        for id in 0..20 {
            cache
                .project(
                    &plan,
                    PrincipalId([id; 32]),
                    &policy,
                    &labels,
                    at(4).sequenced(),
                    None,
                )
                .unwrap();
            assert!(cache.entries.len() <= 8);
        }
    }
}
