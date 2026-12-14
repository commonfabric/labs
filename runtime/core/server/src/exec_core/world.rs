//! Materialized execution state local to the single writer thread.

use super::*;
use commonfabric_core_exec::{RowKey, World, runtime::Destination};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{image, sequencer::RowKey as StoredKey};

#[derive(Default)]
pub struct Worlds {
    pub(super) batch: collaborative::Batch,
    entries: BTreeMap<(LineageId, [u8; 32], [u8; 32]), Projection>,
    touched: BTreeSet<StoredKey>,
}

#[derive(Default)]
pub(super) struct Projection {
    pub history: collaborative::History,
    pub world: World,
    pub dictionary: LabelDictionary,
    pub classes: BTreeMap<u32, TimedLabel>,
    loaded: BTreeSet<RelationId>,
    references: BTreeMap<[u8; 32], RelationId>,
    dirty: BTreeSet<StoredKey>,
    expiry: Option<i64>,
    pub expired: BTreeSet<RelationId>,
    pub head: (u64, u64),
    position: Option<commonfabric_core_kernel::MemoPosition>,
    plan: Option<PlanHash>,
    time: u64,
}

pub(super) fn load(store: &Store) -> HostResult<MemoryImage> {
    Ok(MemoryImage::new(store.read(|s| s.image_positions())?))
}

/// Promotes only relations required by the verified read or write set.
pub(super) fn promote(
    image: &mut MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    relations: BTreeSet<RelationId>,
) -> HostResult<()> {
    promote_with(image, store, plan, relations, None).map(|_| ())
}

pub(super) type Output = (views::Image, BTreeMap<Id, PlanHash>);

pub(super) struct Hydration<'a, 'plan> {
    pub worlds: &'a mut Worlds,
    pub query: &'a projection::Read<'a>,
    pub verified: &'a commonfabric_core_exec::VerifiedPlan<'plan>,
    pub demand: &'a mut Demand,
}

pub(super) fn promote_with(
    image: &mut MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    mut relations: BTreeSet<RelationId>,
    hydration: Option<Hydration<'_, '_>>,
) -> HostResult<Option<Output>> {
    demand::include_targets(plan, &mut relations);
    relations.retain(|&r| image.sequenced().relation(key(plan, r)).is_none());
    if relations.is_empty() {
        return Ok(None);
    }
    let arena = image.accounting();

    let width = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let pending = relations.into_iter().collect::<Vec<_>>();
    // Only a complete, durable read can feed a new projection. Larger
    // requests use the regular image path to bound concurrent readers.
    let mut hydration = hydration.filter(|h| pending.len() <= width && h.worlds.touched.is_empty());
    for batch in pending.chunks(width) {
        let principal = hydration.as_ref().map(|h| h.query.actor.principal);
        let (loaded, prepared) = std::thread::scope(|scope| -> HostResult<_> {
            let mut tasks = Vec::new();
            // Bound the backlog when the writer decodes visible values
            // more slowly than the snapshot readers produce them.
            let (tx, rx) = std::sync::mpsc::sync_channel(width);
            for &r in batch {
                let relation = key(plan, r);
                let mut columns = checked(client::storage_columns(plan, r))?;
                columns.indexes = store.image_indexes(relation)?;
                let mut reader = store.relation_reader()?;
                let tx = tx.clone();
                let arena = &arena;
                let visibility = plan.relations[&r].scope;
                tasks.push(std::thread::Builder::new().spawn_scoped(scope, move || {
                    let Some(p) = principal else {
                        return reader
                            .read(|s| arena.load_relation_from_snapshot(s, relation, &columns));
                    };
                    reader.load_relation(arena, relation, &columns, |batch| {
                        let message = Batch::visible(r, visibility, p, batch);
                        let _ = tx.send(message);
                    })
                })?);
            }
            drop(tx);
            let prepared = hydration
                .as_mut()
                .map(|h| h.collect(plan, image.sequenced(), batch.len(), rx));
            let mut loaded = Vec::with_capacity(batch.len());
            for task in tasks {
                loaded.push(task.join().map_err(|_| "Relation loader failed")??);
            }
            Ok((loaded, prepared.transpose()?))
        })?;
        // Only publish the projection after ordered installation validates
        // every reader against the sequenced position.
        for relation in loaded {
            image.install_loaded_relation(relation, &[])?;
        }
        if let (Some((projection, output)), Some(h)) = (prepared, hydration.as_mut()) {
            let p = h.query.actor.principal;
            h.worlds.make_room(plan, p, h.query.policy.instance);
            h.worlds.entries.insert(
                (plan.header.lineage, h.query.policy.instance, p.0),
                projection,
            );
            return Ok(Some(output));
        }
    }
    Ok(None)
}

enum Batch {
    Ids(RelationId, Vec<[u8; 32]>),
    Rows(Vec<ConfirmedRow>),
}

impl Batch {
    fn visible(
        relation: RelationId,
        scope: Scope,
        p: PrincipalId,
        batch: binding::ScanBatch<'_>,
    ) -> Self {
        match batch {
            binding::ScanBatch::Headers(headers) => Self::Ids(
                relation,
                headers
                    .filter_map(|(id, part, owner)| visible_to(scope, part, owner, p).then_some(id))
                    .collect(),
            ),
            binding::ScanBatch::Rows(rows) => Self::Rows(
                rows.iter()
                    .filter(|row| visible_to(scope, row.partition, row.owner, p))
                    .map(|row| confirmed_row(relation, row.clone().into()))
                    .collect(),
            ),
        }
    }
}

impl Hydration<'_, '_> {
    fn collect(
        &mut self,
        plan: &ExecutablePlan,
        root: &image::Root,
        mut pending: usize,
        rx: std::sync::mpsc::Receiver<Batch>,
    ) -> HostResult<(Projection, Output)> {
        let loaded = loaded_relations(plan, root);
        let mut projection = Projection {
            loaded,
            head: (root.positions().generation, root.positions().batch),
            ..Default::default()
        };
        projection
            .dictionary
            .advance_positions(self.query.policy.position)?;
        projection.load(
            plan,
            self.query.policy,
            self.query.labels,
            root,
            self.query.actor.principal,
            vec![],
        )?;
        projection.mark_current(self.verified.hash(), self.query.policy);
        // A row can refer to a later range or another relation. Register
        // every visible target before decoding the first reference. The
        // writer alone owns the dictionary and the non-Send World.
        let mut queued = Vec::new();
        let mut remaining = 0usize;
        while pending != 0 {
            match rx.recv()? {
                Batch::Ids(relation, ids) => {
                    pending -= 1;
                    projection.loaded.insert(relation);
                    remaining += ids.len();
                    let expected = projection.references.len() + ids.len();
                    projection
                        .references
                        .extend(ids.into_iter().map(|id| (id, relation)));
                    if projection.references.len() != expected {
                        return Err("Duplicate row identity".into());
                    }
                }
                batch => queued.push(batch),
            }
        }
        let mut batches = queued.into_iter().chain(rx);
        while remaining != 0 {
            let Some(Batch::Rows(rows)) = batches.next() else {
                return Err("Incomplete relation".into());
            };
            remaining = remaining
                .checked_sub(rows.len())
                .ok_or("Unexpected row count")?;
            projection.update(plan, self.query.policy, self.query.labels, rows, true)?;
        }
        let output = self
            .query
            .evaluate(self.verified, self.demand, &mut projection)?;
        Ok((projection, output))
    }
}

fn loaded_relations(plan: &ExecutablePlan, root: &image::Root) -> BTreeSet<RelationId> {
    plan.relations
        .keys()
        .copied()
        .filter(|&r| root.relation(key(plan, r)).is_some())
        .collect()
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
            if let Some(row) = source.unindexed_row(slot)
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
    fn make_room(&mut self, plan: &ExecutablePlan, p: PrincipalId, instance: [u8; 32]) {
        let cache_key = (plan.header.lineage, instance, p.0);
        if self.entries.len() >= 8 && !self.entries.contains_key(&cache_key) {
            self.entries.pop_first();
        }
    }

    pub(super) fn observe(&mut self, result: &EventOverlay) {
        self.batch.decide(result.commit_decision.applied());
        for k in result
            .upserts
            .iter()
            .map(|(r, row)| (*r, row.id))
            .chain(result.deletes.iter().copied())
        {
            self.touched.insert(k);
            for ((lineage, _, _), entry) in &mut self.entries {
                if *lineage == k.0.lineage {
                    entry.dirty.insert(k);
                }
            }
        }
    }

    pub(super) fn committed(&mut self, generation: u64, batch: u64) {
        self.batch.finish();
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
        verified: &commonfabric_core_exec::VerifiedPlan,
        p: PrincipalId,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        root: &image::Root,
        overlay: Option<&OverlayView>,
    ) -> HostResult<&mut Projection> {
        let plan = verified.executable();
        let loaded = loaded_relations(plan, root);
        self.make_room(plan, p, policy.instance);
        let entry = self
            .entries
            .entry((plan.header.lineage, policy.instance, p.0))
            .or_default();
        let head = (root.positions().generation, root.positions().batch);
        // Mark the entry invalid until all fallible updates have succeeded.
        let position = entry.position.take();
        let rebuild = entry.head != head
            || entry.loaded != loaded
            || entry.plan != Some(verified.hash())
            || entry.time > policy.time
            || position != Some(policy.position)
            || entry.expiry.is_some_and(|t| t <= policy.time as i64);
        if rebuild {
            *entry = Projection::default();
            entry.dictionary.advance_positions(policy.position)?;
            entry.head = head;
            entry.dirty.extend(
                self.touched
                    .iter()
                    .filter(|(r, _)| r.lineage == plan.header.lineage),
            );
            entry.loaded = loaded;
        }
        let mut changed = Vec::new();
        for &(k, id) in &entry.dirty {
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
                changed.push(confirmed_row(k.relation, row));
            }
        }
        if rebuild {
            entry.load(plan, policy, labels, root, p, changed)?;
        } else {
            entry.register(&changed)?;
            entry.update(plan, policy, labels, changed, true)?;
        }
        entry.mark_current(verified.hash(), policy);
        if overlay.is_some() && collaborative::enabled(plan) {
            self.batch.project(entry, plan, labels)?;
        }
        Ok(entry)
    }
}

impl Projection {
    fn mark_current(&mut self, hash: PlanHash, policy: &BrowserPolicy) {
        self.dirty.clear();
        self.position = Some(policy.position);
        self.plan = Some(hash);
        self.time = policy.time;
    }

    fn register(&mut self, rows: &[ConfirmedRow]) -> HostResult<()> {
        for row in rows {
            if self.references.insert(row.row.id, row.relation).is_some() {
                return Err("Duplicate row identity".into());
            }
        }
        Ok(())
    }

    /// Registers all visible targets before decoding any fields. Input
    /// binding needs just the live singleton headers. Their fields, including
    /// references into later batches, go through the same decoder as the rest.
    fn load(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        root: &image::Root,
        principal: PrincipalId,
        changed: Vec<ConfirmedRow>,
    ) -> HostResult<()> {
        const BATCH: usize = 256;
        let inputs = policy
            .inputs
            .values()
            .map(|f| f.relation)
            .collect::<BTreeSet<_>>();
        let mut headers = vec![];
        let mut ranges = vec![];
        for &relation in &self.loaded {
            let key = key(plan, relation);
            let source = root.relation(key).ok_or("Missing loaded relation")?;
            let mut slots = vec![];
            let input = inputs.contains(&relation);
            for slot in source.slots() {
                let row = source.row_header(slot).ok_or("Missing live row")?;
                if !visible(plan, relation, &row, principal) || self.dirty.contains(&(key, row.id))
                {
                    continue;
                }
                if self.references.insert(row.id, relation).is_some() {
                    return Err("Duplicate row identity".into());
                }
                if input {
                    headers.push(ConfirmedRow { relation, row });
                }
                slots.push(slot);
            }
            ranges.push((relation, source, slots));
        }
        self.register(&changed)?;
        for r in &changed {
            if inputs.contains(&r.relation) {
                headers.push(ConfirmedRow {
                    relation: r.relation,
                    row: image::Row {
                        id: r.row.id,
                        labels: r.row.labels,
                        expiry: r.row.expiry,
                        ..Default::default()
                    },
                });
            }
        }
        self.update(plan, policy, labels, headers, false)?;
        for (relation, source, slots) in ranges {
            for chunk in slots.chunks(BATCH) {
                let mut rows = Vec::with_capacity(chunk.len());
                for &slot in chunk {
                    let row = source.unindexed_row(slot).ok_or("Missing live row")?;
                    rows.push(ConfirmedRow { relation, row });
                }
                self.update(plan, policy, labels, rows, true)?;
            }
        }
        if !changed.is_empty() {
            self.update(plan, policy, labels, changed, true)?;
        }
        Ok(())
    }

    fn update(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        changed: Vec<ConfirmedRow>,
        incremental: bool,
    ) -> HostResult<()> {
        for row in &changed {
            if let Some(t) = row.row.expiry {
                if t > policy.time as i64 {
                    self.expiry = Some(self.expiry.map_or(t, |old| old.min(t)));
                } else {
                    self.expired.insert(row.relation);
                }
            }
        }
        for (id, label) in table(labels, policy, &changed)? {
            if let std::collections::btree_map::Entry::Vacant(e) = self.classes.entry(id) {
                e.insert(self.dictionary.intern(label)?);
            }
        }
        if !incremental {
            self.world = checked(client::materialize(
                policy,
                plan,
                changed,
                &mut self.dictionary,
                &self.classes,
            ))?;
            bind_collection_floors(plan, &mut self.world);
        } else {
            checked(client::update_rows(
                &mut self.world,
                policy,
                plan,
                changed,
                &self.classes,
                &self.dictionary.public(),
                &self.references,
            ))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_resolves_forward_references_only_to_visible_rows_across_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let mut plan = fixture::fixture();
        let relation = plan.relations.get_mut(&fixture::REL).unwrap();
        relation.fields.get_mut(&fixture::KEY).unwrap().ty = fixture::field(fixture::REF);
        let columns = client::storage_columns(&plan, fixture::REL).unwrap();
        let id = |n: u32| {
            let mut bytes = [0; 32];
            bytes[..4].copy_from_slice(&n.to_be_bytes());
            bytes
        };
        for partition in [0, 1] {
            let mut image = MemoryImage::new(Default::default());
            let rows = (0..513).map(|n| image::Row {
                id: id(n),
                partition: if n == 512 { partition } else { 0 },
                fields: [(fixture::KEY.0, Stored::Ref(id(512)))].into(),
                ..Default::default()
            });
            let relation = image
                .accounting()
                .build_relation(key(&plan, fixture::REL), &columns, rows)
                .unwrap();
            image
                .install_relation(relation, &Default::default(), &[])
                .unwrap();
            let principal = PrincipalId([9; 32]);
            let mut projection = Projection {
                loaded: [fixture::REL].into(),
                ..Default::default()
            };
            projection
                .dictionary
                .advance_positions(policy.position)
                .unwrap();
            let result = projection.load(
                &plan,
                &policy,
                &labels,
                image.sequenced(),
                principal,
                vec![],
            );
            if partition != 0 {
                assert!(result.is_err());
                continue;
            }
            result.unwrap();
            let all = super::rows(image.sequenced(), &plan, principal, [fixture::REL]).unwrap();
            let expected = client::materialize(
                &policy,
                &plan,
                all,
                &mut projection.dictionary,
                &projection.classes,
            )
            .unwrap();
            assert_eq!(projection.world.rows.len(), 513);
            for (key, row) in &expected.rows {
                assert_eq!(&projection.world.rows[key], row);
            }
        }
    }

    #[test]
    fn reused_projections_respect_expiry_in_both_time_directions_and_retry_failed_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let mut image = MemoryImage::new(Default::default());
        let mut row = fixture::confirmed(1, 1).row;
        row.expiry = Some(10);
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let relation = image
            .accounting()
            .build_relation(key(&source, fixture::REL), &columns, [row])
            .unwrap();
        image
            .install_relation(relation, &Default::default(), &[])
            .unwrap();
        let mut cache = Worlds::default();
        let principal = PrincipalId([9; 32]);
        let mut policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        for (time, expected) in [(9, 1), (10, 0), (9, 1)] {
            policy.time = time;
            let projection = cache
                .project(&plan, principal, &policy, &labels, image.sequenced(), None)
                .unwrap();
            assert_eq!(projection.world.rows.len(), expected);
        }
        // A missing class must not leave a half-built world for the retry.
        policy.time = 8;
        policy.bindings.insert(PolicyId(1), u32::MAX);
        assert!(
            cache
                .project(&plan, principal, &policy, &labels, image.sequenced(), None)
                .is_err()
        );
        policy.bindings.clear();
        let retry = cache
            .project(&plan, principal, &policy, &labels, image.sequenced(), None)
            .unwrap();
        assert_eq!(retry.world.rows.len(), 1);
    }

    #[test]
    fn projections_survive_contiguous_turns_and_invalidate_on_position_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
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
        after_gap.classes.insert(42, after_gap.dictionary.public());
        let mut replacement = source.clone();
        replacement.constants[0] = Constant::Value {
            ty: fixture::INT,
            value: Literal::Int { value: 99 },
        };
        let replacement = commonfabric_core_verify::verify_plan(&replacement).unwrap();
        let same_lineage = cache
            .project(&replacement, p, &policy, &labels, at(4).sequenced(), None)
            .unwrap();
        assert!(!same_lineage.classes.contains_key(&42));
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
