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
pub(super) struct Last {
    relations: BTreeMap<RelationKey, u64>,
    /// The last change whose owners are unknown. It counts for all of them.
    shared: BTreeMap<RelationKey, u64>,
    owners: BTreeMap<(RelationKey, Owner), u64>,
}

impl Last {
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

    fn insert(&mut self, relation: RelationKey, batch: u64) {
        self.relations.insert(relation, batch);
        self.shared.insert(relation, batch);
    }

    fn change(&mut self, relation: RelationKey, owner: Owner, batch: u64) {
        self.relations.insert(relation, batch);
        if self.owners.len() >= Self::MAX_OWNERS && !self.owners.contains_key(&(relation, owner)) {
            for ((relation, _), batch) in std::mem::take(&mut self.owners) {
                let last = self.shared.entry(relation).or_default();
                *last = batch.max(*last);
            }
        }
        self.owners.insert((relation, owner), batch);
    }
}

#[derive(Default)]
pub(super) struct Revisions {
    pub(super) rows: Last,
    /// The changes with which a reader gained or lost a row. A field that names
    /// the row changes with it, and the relation of the field does not.
    pub(super) members: Last,
    /// The batch whose changes `attribute` has assigned to their owners.
    attributed: Option<u64>,
}

impl Revisions {
    /// Records a change that concerns the rows of every owner.
    pub(super) fn insert(&mut self, relation: RelationKey, batch: u64) {
        self.rows.insert(relation, batch);
        self.members.insert(relation, batch);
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
        for &(relation, id) in changed {
            let roots = [before, after].map(|root| root.relation(relation));
            if roots.iter().any(Option::is_none) {
                self.insert(relation, batch);
            }
            let [old, new] = roots.map(|source| {
                let source = source?;
                let row = source.slot(&id).and_then(|slot| source.row_header(slot))?;
                Some((row.owner, row.partition))
            });
            for (owner, _) in [old, new].into_iter().flatten() {
                self.rows.change(relation, owner, batch);
                if old != new {
                    self.members.change(relation, owner, batch);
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
            self.rows.relations.insert(relation, batch);
            if !attributed {
                self.insert(relation, batch);
            }
        }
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
        revisions.insert(RELATION, 1);
        revisions.rows.change(RELATION, personal(alice), 2);
        revisions.rows.change(RELATION, bob.0, 3);
        revisions.rows.change(RELATION, supplier, 4);
        revisions.rows.change(RELATION, instance, 5);
        revisions.attributed = Some(5);
        revisions.commit(5, &[(RELATION, [6; 32])]);
        let last = |selection, scope| {
            [alice, bob].map(|p| revisions.rows.selected(RELATION, selection, scope, p))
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
        let of = |revisions: &Revisions, owner| revisions.rows.of(relation, [owner; 32]);
        let last = [1, 2, 3, 4, 5, 6].map(|owner| of(&revisions, owner));
        assert_eq!(last, [1, 1, 0, 1, 1, 0]);

        // An edit takes no row from its owner and gives none.
        let members = |revisions: &Revisions| {
            [1, 2, 3, 4, 5].map(|owner| revisions.members.of(relation, [owner; 32]))
        };
        assert_eq!(members(&revisions), [1, 1, 0, 1, 1]);
        image.publish_durable();
        let edited = image.sequenced().clone();
        let mut row = row(3, 3);
        row.version += 1;
        image.sequence(image::DeltaBatch {
            positions: image::PositionDelta {
                batch: 2,
                ..Default::default()
            },
            changes: vec![upsert(row)],
        })?;
        let edit = [(relation, [3; 32])];
        let mut last = Revisions::default();
        last.attribute(&edited, image.sequenced(), 2, &edit);
        last.commit(2, &edit);
        assert_eq!(of(&last, 3), 2);
        assert_eq!(members(&last), [0; 5]);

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
        revisions.rows.change(RELATION, [3; 32], 5);
        revisions.attributed = Some(5);
        revisions.commit(5, &[(RELATION, [9; 32])]);
        let of = |r: &Revisions| [r.rows.of(RELATION, [3; 32]), r.rows.of(RELATION, [4; 32])];
        assert_eq!(of(&revisions), [5, 0]);
        // The owners of an earlier batch say nothing about this one.
        revisions.commit(6, &[(RELATION, [9; 32])]);
        assert_eq!(of(&revisions), [6, 6]);
        revisions.insert(RELATION, 7);
        assert_eq!(of(&revisions), [7, 7]);
        assert_eq!(revisions.rows.get(&RELATION), Some(&7));
    }

    #[test]
    fn the_owners_are_forgotten_together_and_lose_no_change() {
        let mut revisions = Revisions::default();
        let owner = |n: usize| {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_le_bytes());
            id
        };
        for n in 0..=Last::MAX_OWNERS {
            revisions.rows.change(RELATION, owner(n), n as u64 + 1);
        }
        assert_eq!(revisions.rows.owners.len(), 1);
        for n in [0, Last::MAX_OWNERS - 1, Last::MAX_OWNERS] {
            assert!(revisions.rows.of(RELATION, owner(n)) > n as u64);
        }
    }
}
