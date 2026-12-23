//! Immutable parts of native subscriptions to the same installed instance.
//! Membership, positions, clearance and ordering stay on each subscription.

use super::{BrowserSubscription, ConfirmedRow, Snapshot, Value, views};
use commonfabric_core_ir::identity::Id;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::{Rc, Weak},
};

struct Pool<T> {
    variants: BTreeMap<Id, Vec<Weak<T>>>,
    sweep_at: usize,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            variants: BTreeMap::new(),
            sweep_at: 256,
        }
    }
}

impl<T: Eq> Pool<T> {
    fn share(&mut self, id: Id, row: &mut Rc<T>) {
        if self.variants.len() >= self.sweep_at {
            self.sweep();
        }
        let versions = self.variants.entry(id).or_default();
        versions.retain(|v| v.strong_count() != 0);
        for candidate in versions.iter().filter_map(Weak::upgrade) {
            if Rc::ptr_eq(&candidate, row) {
                return;
            }
            if candidate == *row {
                *row = candidate;
                return;
            }
        }
        versions.push(Rc::downgrade(row));
    }

    fn sweep(&mut self) {
        self.variants.retain(|_, versions| {
            versions.retain(|v| v.strong_count() != 0);
            !versions.is_empty()
        });
        self.sweep_at = 256.max(self.variants.len().saturating_mul(2));
    }
}

#[derive(Default)]
struct Pools {
    inputs: Pool<ConfirmedRow>,
    projected: Pool<views::Row>,
    decoded: Pool<Value>,
}

#[derive(Default, Clone)]
pub(super) struct Shared {
    pools: Rc<RefCell<Pools>>,
    peak: usize,
    input_peak: std::cell::Cell<usize>,
}

// Weak references keep allocations alive after their values drop. A small
// surviving window must not pin the allocations of a retired large window.
pub(super) fn release(retired: Option<Snapshot>) {
    if let Some(old) = retired {
        let pool = old.shared;
        drop(old.confirmed);
        drop(old.views);
        drop(old.delivered);
        if Rc::strong_count(&pool.pools) > 1 {
            pool.sweep();
        }
    }
}

impl Shared {
    fn sweep(&self) {
        let mut pools = self.pools.borrow_mut();
        pools.inputs.sweep();
        pools.projected.sweep();
        pools.decoded.sweep();
    }

    pub fn for_window<'a>(
        snapshots: impl Iterator<Item = &'a Snapshot>,
        request: &BrowserSubscription,
        partition: u32,
    ) -> Self {
        snapshots
            .filter(|s| {
                s.request.space == request.space
                    && s.request.instance == request.instance
                    && s.request.plan == request.plan
                    && s.policy.partition == partition
            })
            .map(|s| Self {
                pools: s.shared.pools.clone(),
                ..Self::default()
            })
            .next()
            .unwrap_or_default()
    }

    // Called only after validation. Exact equality includes every field,
    // nested label and reference. Decoded records come directly from restore,
    // before session overlays, prediction or query cursor selection.
    pub fn intern(&mut self, image: &mut views::ClientImage, delivered: &mut views::Delivered) {
        // A shrinking live window may never insert another ID. Reclaim
        // abandoned entries as its footprint halves, even without growth.
        let size = image
            .values()
            .map(|v| v.rows.len() + v.support.len() + v.members.len())
            .sum::<usize>();
        if self.peak != 0 && size <= self.peak / 2 {
            self.sweep();
            self.peak = 0;
        }
        self.peak = self.peak.max(size);
        let mut pools = self.pools.borrow_mut();
        for window in image.values_mut() {
            for row in window
                .rows
                .iter_mut()
                .chain(window.support.values_mut())
                .chain(window.members.values_mut())
            {
                pools.projected.share(row.id, row);
            }
        }
        for output in delivered.values_mut() {
            for row in &mut output.rows {
                pools.decoded.share(row.id, &mut row.record.value);
            }
        }
    }

    pub(super) fn inputs(&self, rows: &mut super::image::Residents, changes: Vec<ConfirmedRow>) {
        let mut pools = self.pools.borrow_mut();
        for value in changes {
            let mut row = Rc::new(value);
            pools.inputs.share(Id::from_bytes(row.row.id), &mut row);
            rows.insert((row.relation, row.row.id), row);
        }
        let peak = self.input_peak.get();
        if peak != 0 && rows.len() <= peak / 2 {
            pools.inputs.sweep();
            self.input_peak.set(rows.len());
        } else {
            self.input_peak.set(peak.max(rows.len()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser_fixture::*;
    use crate::client::{BrowserCore, Confirmed, ConfirmedDelta, Frame, Refusal, RowEdit};
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::schema::Value as Stored;

    fn update(id: u8, label: Label) -> views::Edit {
        views::Edit::Update {
            id: Id::from_bytes([id; 32]),
            label: Some(Label::default()),
            support: None,
            fields: [(
                KEY.0,
                Some(views::Field {
                    value: Some(Stored::Int(7)),
                    labels: vec![label],
                    references: Default::default(),
                    wrapped: false,
                }),
            )]
            .into(),
        }
    }

    fn overlap() -> BrowserCore {
        let mut plan = fixture();
        scan_template(&mut plan, REL, ROW);
        let mut core = BrowserCore::default();
        for (sub, ids, instance) in [(1, [1, 2], 2), (2, [2, 3], 2), (3, [2, 3], 3)] {
            let mut first = baseline(&plan);
            first.sequence = u64::from(sub);
            first.subscription.id = sub;
            first.subscription.instance = vec![instance];
            first.rows = ids.map(|id| confirmed(id, 1)).into();
            let mut edits = vec![views::Edit::Existence(Label::default())];
            for (at, id) in ids.into_iter().enumerate() {
                edits.push(views::Edit::Place {
                    id: Id::from_bytes([id; 32]),
                    at: at as u32,
                });
                edits.push(update(id, Label::default()));
            }
            core.first_with_views(first, vec![], vec![], [((VIEW, 0), edits)].into())
                .unwrap();
        }
        core
    }

    fn change(core: &mut BrowserCore, sub: u32, sequence: u64, label: Label) {
        let frame = Frame {
            sequence,
            plans: vec![],
            settlements: vec![],
            deltas: vec![ConfirmedDelta {
                subscription: sub,
                space_position: 2,
                user_position: None,
                request_id: None,
                window: None,
                policy: None,
                edits: vec![RowEdit::Put(Box::new(confirmed(2, 2)))],
            }],
        };
        core.frame_with_views(
            frame,
            vec![],
            [(sub, [((VIEW, 0), vec![update(2, label)])].into())].into(),
        )
        .unwrap();
    }

    fn input(core: &BrowserCore, sub: u32) -> &Rc<ConfirmedRow> {
        core.snapshots[&sub]
            .confirmed
            .resident()
            .get(&(REL, [2; 32]))
            .unwrap()
    }

    fn projected(core: &BrowserCore, sub: u32) -> &Rc<views::Row> {
        &core.snapshots[&sub].views[&(VIEW, 0)].rows[usize::from(sub == 1)]
    }

    fn decoded(core: &BrowserCore, sub: u32) -> &crate::eval::OutputRow {
        &core.snapshots[&sub].delivered.values().next().unwrap().rows[usize::from(sub == 1)]
    }

    #[test]
    fn overlapping_pages_share_only_exact_rows_and_keep_independent_ordinals() {
        let mut core = overlap();
        for (sub, shared) in [(2, true), (3, false)] {
            assert_eq!(Rc::ptr_eq(input(&core, 1), input(&core, sub)), shared);
            assert_eq!(
                Rc::ptr_eq(projected(&core, 1), projected(&core, sub)),
                shared
            );
            assert_eq!(
                Rc::ptr_eq(
                    &decoded(&core, 1).record.value,
                    &decoded(&core, sub).record.value
                ),
                shared
            );
        }
        use crate::runtime::QueryOrder;
        assert!(matches!(*decoded(&core, 1).order, QueryOrder::Ordinal(1)));
        assert!(matches!(*decoded(&core, 2).order, QueryOrder::Ordinal(0)));

        let restricted = Label {
            confidentiality: vec![vec![Atom::Expires(40)]],
            ..Default::default()
        };
        change(&mut core, 1, 4, restricted.clone());
        assert_eq!(input(&core, 2).row.version, 1);
        assert!(!Rc::ptr_eq(input(&core, 1), input(&core, 2)));
        assert!(!Rc::ptr_eq(projected(&core, 1), projected(&core, 2)));
        assert!(!Rc::ptr_eq(
            &decoded(&core, 1).record.value,
            &decoded(&core, 2).record.value
        ));
        assert!(
            projected(&core, 2).fields[&KEY.0].labels[0]
                .confidentiality
                .is_empty()
        );

        change(&mut core, 2, 5, restricted);
        assert!(Rc::ptr_eq(input(&core, 1), input(&core, 2)));
        assert!(Rc::ptr_eq(projected(&core, 1), projected(&core, 2)));
        assert!(Rc::ptr_eq(
            &decoded(&core, 1).record.value,
            &decoded(&core, 2).record.value
        ));
        let held = Rc::downgrade(projected(&core, 2));
        let owner = core.snapshots[&2].shared.clone();
        core.unsubscribe(1);
        assert!(held.upgrade().is_some());
        assert_eq!(owner.pools.borrow().inputs.variants.len(), 2);
        assert_eq!(owner.pools.borrow().projected.variants.len(), 2);
        assert_eq!(owner.pools.borrow().decoded.variants.len(), 2);
        core.unsubscribe(2);
        assert!(held.upgrade().is_none());
        assert!(owner.pools.borrow().inputs.variants.is_empty());
        assert!(owner.pools.borrow().projected.variants.is_empty());
        assert!(owner.pools.borrow().decoded.variants.is_empty());
    }

    #[test]
    fn a_live_window_that_shrinks_releases_the_last_copy_of_each_removed_row() {
        let mut core = overlap();
        let delta = ConfirmedDelta {
            subscription: 1,
            request_id: None,
            policy: None,
            window: None,
            space_position: 2,
            user_position: None,
            edits: vec![RowEdit::Remove {
                relation: REL,
                id: [1; 32],
            }],
        };
        let changes = [(
            (VIEW, 0),
            vec![views::Edit::Remove(Id::from_bytes([1; 32]))],
        )]
        .into();
        core.frame_with_views(
            Frame {
                sequence: 4,
                plans: vec![],
                deltas: vec![delta],
                settlements: vec![],
            },
            vec![],
            [(1, changes)].into(),
        )
        .unwrap();
        let pools = core.snapshots[&1].shared.pools.borrow();
        assert_eq!(pools.inputs.variants.len(), 2);
        assert_eq!(pools.projected.variants.len(), 2);
        assert_eq!(pools.decoded.variants.len(), 2);
        assert!(Rc::ptr_eq(input(&core, 1), input(&core, 2)));
    }

    #[test]
    fn closing_a_large_sibling_frees_its_weak_index_entries() {
        let plan = fixture();
        let mut core = BrowserCore::default();
        core.first(baseline(&plan)).unwrap();
        let mut large = baseline(&plan);
        large.sequence = 2;
        large.subscription.id = 2;
        large.rows = (1..=200).map(|id| confirmed(id, 1)).collect();
        core.first(large).unwrap();
        let size = |core: &BrowserCore| {
            core.snapshots[&1]
                .shared
                .pools
                .borrow()
                .inputs
                .variants
                .len()
        };
        assert_eq!(size(&core), 200);
        core.unsubscribe(2);
        assert_eq!(size(&core), 1);
    }

    #[test]
    fn an_update_stages_only_the_edited_keys_and_leaves_other_allocations_alone() {
        let plan = fixture();
        let shared = Shared::default();
        let row = |id: usize, version| {
            let mut value = confirmed(2, version);
            value.row.id[..8].copy_from_slice(&(id as u64).to_be_bytes());
            value
        };
        let mut image =
            Confirmed::new(&plan, (0..super::super::MAX_ROWS).map(|i| row(i, 1))).unwrap();
        image.intern(&shared);
        let key = (REL, row(3, 1).row.id);
        let untouched = Rc::downgrade(&image.resident()[&key]);
        let updated = (REL, row(0, 1).row.id);
        image
            .stage(
                &plan,
                vec![
                    RowEdit::Remove {
                        relation: REL,
                        id: updated.1,
                    },
                    RowEdit::Put(Box::new(row(0, 2))),
                    RowEdit::Put(Box::new(row(0, 3))),
                ],
            )
            .unwrap();
        assert_eq!(image.staged_len(), 1);
        image.finish(true, &shared);
        assert_eq!(image.resident().len(), super::super::MAX_ROWS);
        assert_eq!(image.resident()[&updated].row.version, 3);
        assert!(Rc::ptr_eq(
            &untouched.upgrade().unwrap(),
            &image.resident()[&key]
        ));
    }

    #[test]
    fn a_rejected_input_batch_keeps_shared_rows_unchanged() {
        let plan = fixture();
        let mut a = Confirmed::new(&plan, vec![confirmed(2, 1)]).unwrap();
        let mut b = Confirmed::new(&plan, vec![confirmed(2, 1)]).unwrap();
        let shared = Shared::default();
        a.intern(&shared);
        b.intern(&shared);
        let key = (REL, [2; 32]);
        assert!(Rc::ptr_eq(&a.resident()[&key], &b.resident()[&key]));
        a.stage(
            &plan,
            vec![RowEdit::Remove {
                relation: REL,
                id: key.1,
            }],
        )
        .unwrap();
        let mut bad = confirmed(2, 2);
        bad.row.reference_labels.insert(KEY.0, Default::default());
        assert_eq!(
            b.stage(&plan, vec![RowEdit::Put(Box::new(bad))]),
            Err(Refusal::InvalidInput)
        );
        a.finish(false, &shared);
        assert!(Rc::ptr_eq(&a.resident()[&key], &b.resident()[&key]));
        a.stage(
            &plan,
            vec![RowEdit::Remove {
                relation: REL,
                id: key.1,
            }],
        )
        .unwrap();
        a.finish(true, &shared);
        assert!(a.resident().is_empty());
        assert_eq!(b.resident()[&key].row.version, 1);
    }
}
