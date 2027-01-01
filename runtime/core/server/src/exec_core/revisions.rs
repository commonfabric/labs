//! Counts when the rows of an instance last changed.

use super::*;
use commonfabric_core_store::sequencer::RowKey as Changed;

type Owner = [u8; 32];

/// The batch of the last change to each relation and to the rows of each owner
/// in it. Instances of one lineage share their relations, and the rows of each
/// have an owner of their own.
///
/// These counts live in memory only. A page compares them for equality, so it
/// also takes a lower count, after the image was loaded again, for a change.
#[derive(Default)]
pub(super) struct Revisions {
    relations: BTreeMap<RelationKey, u64>,
    /// The last change whose owners are unknown. It counts for all of them.
    shared: BTreeMap<RelationKey, u64>,
    owners: BTreeMap<(RelationKey, Owner), u64>,
    /// The batch whose changes `attribute` has assigned to their owners.
    attributed: Option<u64>,
}

impl Revisions {
    const MAX_OWNERS: usize = 4_096;

    /// The last change to any row of `relation`.
    pub(super) fn get(&self, relation: &RelationKey) -> Option<&u64> {
        self.relations.get(relation)
    }

    /// The last change that can concern the rows of `owner` in `relation`.
    pub(super) fn of(&self, relation: RelationKey, owner: Owner) -> u64 {
        let own = self.owners.get(&(relation, owner));
        let shared = self.shared.get(&relation);
        own.max(shared).copied().unwrap_or(0)
    }

    /// The last change to the collection that supplies a projection.
    pub(super) fn selected(
        &self,
        relation: RelationKey,
        selection: &install::Selection,
        scope: Scope,
        actor: PrincipalId,
    ) -> u64 {
        match selection.owner(relation.relation, scope, actor) {
            Some(owner) => self.of(relation, owner),
            None => self.get(&relation).copied().unwrap_or_default(),
        }
    }

    /// Records a change that concerns the rows of every owner.
    pub(super) fn insert(&mut self, relation: RelationKey, batch: u64) {
        self.relations.insert(relation, batch);
        self.shared.insert(relation, batch);
    }

    /// Assigns the changes of a batch to the owners of the rows. A row can
    /// change its owner, so this needs the images before and after the batch.
    pub(super) fn attribute(
        &mut self,
        before: &image::Root,
        after: &image::Root,
        batch: u64,
        changed: &[Changed],
    ) {
        if before.positions().batch >= batch {
            return;
        }
        for (relation, id) in changed {
            for root in [before, after] {
                let Some(source) = root.relation(*relation) else {
                    self.shared.insert(*relation, batch);
                    continue;
                };
                if let Some(row) = source.slot(id).and_then(|slot| source.row_header(slot)) {
                    self.change(*relation, row.owner, batch);
                }
            }
        }
        self.attributed = Some(batch);
    }

    /// Records the changes of a batch. They concern every owner if `attribute`
    /// has not seen the batch.
    pub(super) fn commit(&mut self, batch: u64, changed: &[Changed]) {
        let attributed = self.attributed.take() == Some(batch);
        for &(relation, _) in changed {
            self.relations.insert(relation, batch);
            if !attributed {
                self.shared.insert(relation, batch);
            }
        }
    }

    pub(super) fn change(&mut self, relation: RelationKey, owner: Owner, batch: u64) {
        if self.owners.len() >= Self::MAX_OWNERS && !self.owners.contains_key(&(relation, owner)) {
            for ((relation, _), batch) in std::mem::take(&mut self.owners) {
                let last = self.shared.entry(relation).or_default();
                *last = batch.max(*last);
            }
        }
        self.owners.insert((relation, owner), batch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELATION: RelationKey = RelationKey {
        lineage: LineageId([1; 32]),
        relation: RelationId(2),
    };

    #[test]
    fn a_page_tracks_its_personal_rows_and_the_shared_collection() {
        let alice = PrincipalId([1; 32]);
        let bob = PrincipalId([2; 32]);
        let instance = [3; 32];
        let supplier = [4; 32];
        let mut directory = install::DirectoryInputs::unbound(instance, alice, PlanHash([5; 32]));
        directory.borrowed.insert(RELATION.relation, supplier);
        let borrowed = install::Selection {
            directory: Some(directory),
            ..Default::default()
        };
        let configured = install::Selection::default();
        let mut revisions = Revisions::default();
        let personal = |person: PrincipalId| {
            crate::directory::application::owner(supplier, person.0, Scope::PerUser)
        };
        let scoped = borrowed.directory.as_ref().unwrap().collection_scope(
            RELATION.relation,
            Scope::PerUser,
            alice,
        );
        assert_eq!(scoped.owner, personal(alice));
        assert_eq!(scoped.partition, crate::exec_core::partition(alice));
        for (selection, owner, other) in [
            (&borrowed, scoped.owner, alice.0),
            (&configured, alice.0, scoped.owner),
        ] {
            let visible = |id| {
                selection.visible(
                    RELATION.relation,
                    Scope::PerUser,
                    scoped.partition,
                    id,
                    alice,
                )
            };
            assert!(visible(owner));
            assert!(!visible(other));
        }
        revisions.insert(RELATION, 1);
        revisions.change(RELATION, personal(alice), 2);
        revisions.change(RELATION, bob.0, 3);
        revisions.change(RELATION, supplier, 4);
        revisions.change(RELATION, instance, 5);
        revisions.attributed = Some(5);
        revisions.commit(5, &[(RELATION, [6; 32])]);
        let last = |selection, scope| {
            [alice, bob].map(|p| revisions.selected(RELATION, selection, scope, p))
        };
        assert_eq!(last(&borrowed, Scope::PerUser), [2, 1]);
        assert_eq!(last(&configured, Scope::PerUser), [1, 3]);
        assert_eq!(last(&borrowed, Scope::PerSpace), [4, 4]);
        assert_eq!(last(&configured, Scope::PerSpace), [5, 5]);
    }

    #[test]
    fn a_change_concerns_the_owner_before_and_after_it() -> HostResult<()> {
        let relation = key(&fixture::fixture(), fixture::REL);
        let row = |id: u8, owner: u8| image::Row {
            id: [id; 32],
            owner: [owner; 32],
            ..fixture::confirmed(1, 1).row
        };
        let mut image = MemoryImage::new(Default::default());
        let columns = client::storage_columns(&fixture::fixture(), fixture::REL).unwrap();
        let rows = [row(1, 1), row(2, 2), row(3, 3)];
        let built = image
            .accounting()
            .build_relation(relation, &columns, rows)?;
        image.install_relation(built, &Default::default(), &[])?;
        let before = image.sequenced().clone();
        let upsert = |row| image::RowChange::Upsert {
            relation,
            row: Box::new(row),
        };
        let changes = vec![
            upsert(row(1, 4)),
            image::RowChange::Delete {
                relation,
                id: [2; 32],
            },
            upsert(row(5, 5)),
        ];
        image.sequence(image::DeltaBatch {
            positions: image::PositionDelta {
                batch: 1,
                ..Default::default()
            },
            changes,
        })?;
        let changed = [1, 2, 5, 6].map(|id| (relation, [id; 32]));
        let mut revisions = Revisions::default();
        revisions.attribute(&before, image.sequenced(), 1, &changed);
        revisions.commit(1, &changed);
        let of = |revisions: &Revisions, owner| revisions.of(relation, [owner; 32]);
        let last = [1, 2, 3, 4, 5, 6].map(|owner| of(&revisions, owner));
        assert_eq!(last, [1, 1, 0, 1, 1, 0]);

        // An image that has the batch already does not tell the earlier owner.
        revisions.attribute(image.sequenced(), image.sequenced(), 1, &changed);
        revisions.commit(1, &changed);
        assert_eq!(of(&revisions, 3), 1);

        // Without the rows of the relation, nobody knows the owners.
        let unloaded = MemoryImage::new(Default::default());
        revisions.attribute(unloaded.sequenced(), image.sequenced(), 2, &changed);
        assert_eq!(of(&revisions, 6), 2);
        Ok(())
    }

    #[test]
    fn a_change_without_a_known_owner_concerns_each_owner() {
        let mut revisions = Revisions::default();
        revisions.change(RELATION, [3; 32], 5);
        revisions.attributed = Some(5);
        revisions.commit(5, &[(RELATION, [9; 32])]);
        let of = |r: &Revisions| [r.of(RELATION, [3; 32]), r.of(RELATION, [4; 32])];
        assert_eq!(of(&revisions), [5, 0]);
        // The owners of an earlier batch say nothing about this one.
        revisions.commit(6, &[(RELATION, [9; 32])]);
        assert_eq!(of(&revisions), [6, 6]);
        revisions.insert(RELATION, 7);
        assert_eq!(of(&revisions), [7, 7]);
        assert_eq!(revisions.get(&RELATION), Some(&7));
    }

    #[test]
    fn the_owners_are_forgotten_together_and_lose_no_change() {
        let mut revisions = Revisions::default();
        let owner = |n: usize| {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_le_bytes());
            id
        };
        for n in 0..=Revisions::MAX_OWNERS {
            revisions.change(RELATION, owner(n), n as u64 + 1);
        }
        assert_eq!(revisions.owners.len(), 1);
        for n in [0, Revisions::MAX_OWNERS - 1, Revisions::MAX_OWNERS] {
            assert!(revisions.of(RELATION, owner(n)) > n as u64);
        }
    }
}
