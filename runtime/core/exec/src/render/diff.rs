//! Stable mount identities and ordered-list changes.

use super::*;

#[derive(Clone)]
pub(crate) struct Mounted {
    pub instance: InstanceRef,
    pub plan: PlanHash,
    pub template: TemplateId,
    pub row: Option<OutputRow>,
    pub(super) holes: Rc<PlanTable<HoleId, Datum>>,
    pub(super) leaf_cost: usize,
    regions: Vec<(Option<u32>, Option<Mounted>)>,
    pub(super) lists: Vec<Vec<(Id, Mounted)>>,
    reasons: Vec<Option<UnavailableReason>>,
    slots: Vec<Slot>,
    /// The first page on which the element stands for this row and values.
    since: u32,
    /// What it stood for on earlier pages, the latest last.
    before: Option<Rc<Vec<Before>>>,
}

/// What an element stood for on the pages from `since` up to its next value.
#[derive(Clone)]
struct Before {
    since: u32,
    row: Option<OutputRow>,
}

impl Mounted {
    /// Returns what the element stood for on `page`, with the values of that
    /// page. Returns nothing if it stood for another row, or if the element no
    /// longer knows.
    pub fn on(&self, page: u32) -> Option<Option<&OutputRow>> {
        if self.since <= page {
            return Some(self.row.as_ref());
        }
        let before = self.before.iter().flat_map(|before| before.iter());
        let shown = before.rev().find(|before| before.since <= page)?;
        let row = shown.row.as_ref();
        let same = row.is_none_or(|row| self.row.as_ref().is_some_and(|now| now.id == row.id));
        same.then_some(row)
    }

    /// Gives a row its confirmed identifier. The elements that stand for it stay,
    /// and they stood for it on the earlier pages too.
    pub fn rekey(&mut self, from: Id, to: Id, changes: &mut Vec<Change>) {
        if from == to {
            return;
        }
        let before = self.before.iter_mut();
        let before = before.flat_map(|before| Rc::make_mut(before).iter_mut());
        for row in before.map(|before| &mut before.row).chain([&mut self.row]) {
            if let Some(row) = row
                && row.id == from
            {
                row.id = to;
            }
        }
        for (ordinal, list) in self.lists.iter_mut().enumerate() {
            if !list.iter().any(|(key, _)| *key == to)
                && let Some((key, _)) = list.iter_mut().find(|(key, _)| *key == from)
            {
                *key = to;
                changes.push(Change::Rekey {
                    list: ListRef {
                        instance: self.instance.clone(),
                        list: ordinal as u32,
                    },
                    from,
                    to,
                });
            }
            for (_, child) in list {
                child.rekey(from, to, changes);
            }
        }
        for (_, child) in &mut self.regions {
            if let Some(child) = child {
                child.rekey(from, to, changes);
            }
        }
    }

    pub(super) fn visit_slots(
        &self,
        visit: &mut impl FnMut(&Self, u32, &Slot) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        for (index, slot) in self.slots.iter().enumerate() {
            visit(self, index as u32, slot)?;
        }
        for child in self.children() {
            child.visit_slots(visit)?;
        }
        Ok(())
    }

    fn children(&self) -> impl Iterator<Item = &Self> {
        self.regions
            .iter()
            .filter_map(|(_, child)| child.as_ref())
            .chain(self.lists.iter().flatten().map(|(_, child)| child))
    }

    pub(crate) fn collect_nodes<'a>(&'a self, nodes: &mut Vec<(&'a InstanceRef, &'a Self)>) {
        nodes.push((&self.instance, self));
        for child in self.children() {
            child.collect_nodes(nodes);
        }
    }

    pub fn find(&self, instance: &InstanceRef) -> Option<&Self> {
        if &self.instance == instance {
            return Some(self);
        }
        for child in self.children() {
            if let Some(found) = child.find(instance) {
                return Some(found);
            }
        }
        None
    }
}

#[derive(Clone, Default)]
pub(crate) struct Renderer {
    next_id: u32,
    registered: PlanKeys<(PlanHash, TemplateId)>,
    /// The number of the page that this renderer builds.
    page: u32,
    /// The oldest page on which a person can have made a gesture that is still
    /// on its way.
    oldest: u32,
    /// Whether an element of the page stands for something else than before.
    replaced: bool,
    /// The rows that this browser made up for events without an answer. The
    /// answer can say that such a row is one that the page already shows.
    pub predicted: Vec<Id>,
}

impl Renderer {
    /// Keep local child IDs disjoint from externally mounted ancestors.
    pub(super) fn reserve_below(&mut self, first: u32) {
        self.next_id = self.next_id.max(first.saturating_sub(1));
    }

    /// Starts to build `page`. Nobody can name a page before `oldest` any more.
    pub fn begin(&mut self, page: u32, oldest: u32) {
        (self.page, self.oldest, self.replaced) = (page, oldest, false);
    }

    pub fn replaced(&self) -> bool {
        self.replaced
    }

    /// Returns since when an element stands for `node`, and what it stood for
    /// before. `old` is what the page shows at the same address, and `new` says
    /// that no page has shown the address.
    fn history(
        &mut self,
        old: Option<&Mounted>,
        node: &Node,
        new: bool,
    ) -> (u32, Option<Rc<Vec<Before>>>) {
        let Some(old) = old else {
            // The address of a region can have stood for something else before
            // the region closed.
            self.replaced |= !new;
            return (if new { 0 } else { self.page }, None);
        };
        let before = old.before.as_ref();
        let same = old.template == node.template
            && match (&old.row, &node.row) {
                (Some(old), Some(row)) => {
                    old.id == row.id
                        && (Rc::ptr_eq(&old.record.value, &row.record.value)
                            || old.record == row.record)
                }
                (old, row) => old.is_none() && row.is_none(),
            };
        if same && (before.is_none() || old.since > self.oldest) {
            return (old.since, before.cloned());
        }
        if same {
            return (old.since, None);
        }
        self.replaced = true;
        if old.template != node.template {
            return (self.page, None);
        }
        // CLIENT-21: the element forgets a row that it no longer shows, and what
        // it showed of a row that the person may no longer read.
        let refused = |row: &OutputRow| row.record.reason() == Some(UnavailableReason::Refused);
        let now = node.row.as_ref().filter(|row| !refused(row));
        let keeps = |row: &Option<OutputRow>| {
            row.as_ref().is_none_or(|row| {
                now.is_some_and(|now| now.id == row.id) || self.predicted.contains(&row.id)
            })
        };
        let mut kept = Vec::new();
        if keeps(&old.row) {
            kept.push(Before {
                since: old.since,
                row: old.row.clone(),
            });
            // An entry ends where the next one starts.
            let mut end = old.since;
            for entry in before.iter().flat_map(|before| before.iter()).rev() {
                if end <= self.oldest || !keeps(&entry.row) {
                    break;
                }
                kept.push(entry.clone());
                end = entry.since;
            }
            kept.reverse();
        }
        (self.page, (!kept.is_empty()).then(|| Rc::new(kept)))
    }

    pub fn diff(
        &mut self,
        current: &mut Option<Mounted>,
        scene: Scene,
        batch: &mut RenderBatch,
    ) -> Result<(), Refusal> {
        *current = self.render(current.as_ref(), scene, batch)?;
        Ok(())
    }

    /// Builds the next mount tree while the caller retains the last
    /// published tree for event routing and rollback.
    pub(crate) fn render(
        &mut self,
        mut previous: Option<&Mounted>,
        scene: Scene,
        batch: &mut RenderBatch,
    ) -> Result<Option<Mounted>, Refusal> {
        let Scene {
            plan,
            root,
            registrations,
        } = scene;
        if let Some(mount) = previous
            && root
                .as_ref()
                .is_none_or(|root| mount.plan != plan || mount.template != root.template)
        {
            batch.changes.push(Change::Unmount {
                instance: mount.instance.clone(),
            });
            previous = None;
        }
        for (id, registration) in registrations {
            if self.registered.insert((plan, id)) {
                batch.templates.push(registration);
            }
        }
        let Some(node) = root else { return Ok(None) };
        let instance = match previous {
            Some(mount) => mount.instance.clone(),
            None => self.mount(plan, node.template, Parent::Root, batch)?,
        };
        let history = self.history(previous, &node, previous.is_none());
        self.update(plan, instance, previous, node, history, batch)
            .map(Some)
    }

    pub fn remove(current: &mut Option<Mounted>, changes: &mut Vec<Change>) {
        if let Some(current) = current.take() {
            changes.push(Change::Unmount {
                instance: current.instance,
            });
        }
    }

    fn mount(
        &mut self,
        plan: PlanHash,
        template: TemplateId,
        parent: Parent,
        batch: &mut RenderBatch,
    ) -> Result<InstanceRef, Refusal> {
        self.next_id = self.next_id.checked_add(1).ok_or(Refusal::Limit)?;
        let instance = self.next_id;
        batch.changes.push(Change::Mount {
            instance,
            plan,
            template,
            parent,
        });
        Ok(InstanceRef::Explicit(instance))
    }

    fn update(
        &mut self,
        plan: PlanHash,
        instance: InstanceRef,
        previous: Option<&Mounted>,
        node: Node,
        (since, before): (u32, Option<Rc<Vec<Before>>>),
        batch: &mut RenderBatch,
    ) -> Result<Mounted, Refusal> {
        let mut set_hole = |hole, value| {
            batch.changes.push(Change::SetHole {
                instance: instance.clone(),
                hole,
                value,
            })
        };
        if !previous.is_some_and(|old| Rc::ptr_eq(&old.holes, &node.holes)) {
            for (&hole, value) in node.holes.iter() {
                if previous
                    .and_then(|old| old.holes.get(&hole))
                    .is_none_or(|old| old != value)
                {
                    set_hole(hole, value.clone());
                }
            }
            if let Some(old) = previous {
                for (&hole, value) in old.holes.iter() {
                    if !node.holes.contains_key(&hole) {
                        set_hole(hole, Datum::new(Value::Undefined, value.label.clone()));
                    }
                }
            }
        }
        let new = previous.is_none() && since == 0;
        let mut regions = Vec::with_capacity(node.regions.len());
        for (index, (arm, node)) in node.regions.into_iter().enumerate() {
            let region = index as u32;
            let previous = previous.and_then(|old| old.regions.get(index));
            let changed = previous.as_ref().is_none_or(|(before, _)| *before != arm);
            if changed {
                batch.changes.push(Change::SetRegion {
                    instance: instance.clone(),
                    region,
                    arm,
                });
            }
            let child = if let Some(node) = node {
                let old = previous.and_then(|(_, mount)| mount.as_ref());
                let history = self.history(old, &node, new);
                let old = old.filter(|_| !changed);
                let child = InstanceRef::Region(Box::new(instance.clone()), region);
                Some(self.update(plan, child, old, node, history, batch)?)
            } else {
                None
            };
            regions.push((arm, child));
        }

        let mut lists = Vec::with_capacity(node.lists.len());
        for (index, desired) in node.lists.into_iter().enumerate() {
            let list = ListRef {
                instance: instance.clone(),
                list: index as u32,
            };
            lists.push(
                self.list(
                    plan,
                    &list,
                    previous
                        .and_then(|old| old.lists.get(index))
                        .map_or(&[], Vec::as_slice),
                    desired,
                    batch,
                )?,
            );
            let reason = node.reasons[index];
            if previous.and_then(|old| old.reasons[index]) != reason {
                batch.changes.push(Change::ListReason { list, reason });
            }
        }
        Ok(Mounted {
            instance,
            plan,
            template: node.template,
            row: node.row,
            holes: node.holes,
            leaf_cost: node.leaf_cost,
            regions,
            lists,
            reasons: node.reasons,
            slots: node.slots,
            since,
            before,
        })
    }

    fn list(
        &mut self,
        plan: PlanHash,
        list: &ListRef,
        current: &[(Id, Mounted)],
        mut desired: Vec<(Id, Node)>,
        batch: &mut RenderBatch,
    ) -> Result<Vec<(Id, Mounted)>, Refusal> {
        // Index the desired keys once. Keep the mounts in desired
        // order so the reverse pass can move them directly into the result.
        let mut positions = crate::positions(desired.len());
        for (i, (key, _)) in desired.iter().enumerate() {
            crate::position(&mut positions, *key, i);
        }
        let mut retained = Vec::with_capacity(desired.len());
        retained.resize_with(desired.len(), || None);
        for (position, (key, mounted)) in current.iter().enumerate() {
            if let Some(&i) = positions.get(key) {
                retained[i] = Some((position, mounted));
            } else {
                batch.changes.push(Change::ListRemove {
                    list: list.clone(),
                    key: *key,
                });
            }
        }
        let keep = increasing(&retained);
        let mut before = None;
        let mut result = Vec::with_capacity(desired.len());
        while let Some((key, node)) = desired.pop() {
            let old = retained.pop().expect("One position per desired mount");
            let i = desired.len();
            let (instance, insert) = if let Some((_, mounted)) = old {
                if !keep[i] {
                    batch.changes.push(Change::ListMove {
                        list: list.clone(),
                        key,
                        before,
                    });
                }
                (mounted.instance.clone(), None)
            } else {
                let mounted =
                    self.mount(plan, node.template, Parent::ListItem(list.clone()), batch)?;
                let InstanceRef::Explicit(item) = mounted else {
                    unreachable!("list item mount")
                };
                (mounted, Some(item))
            };
            let old = old.map(|(_, mount)| mount);
            let history = self.history(old, &node, old.is_none());
            let mounted = self.update(plan, instance, old, node, history, batch)?;
            if let Some(item) = insert {
                batch.changes.push(Change::ListInsert {
                    list: list.clone(),
                    key,
                    before,
                    item,
                });
            }
            before = Some(key);
            result.push((key, mounted));
        }
        result.reverse();
        Ok(result)
    }
}

/// Retains a longest subsequence already in order, minimizing list moves.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn increasing(items: &[Option<(usize, &Mounted)>]) -> Vec<bool> {
    let mut ends = Vec::<(usize, usize)>::new();
    let mut parents = vec![None; items.len()];
    for (i, item) in items.iter().enumerate() {
        let Some((position, _)) = item else { continue };
        let length = ends.partition_point(|(end, _)| end < position);
        parents[i] = length.checked_sub(1).map(|index| ends[index].1);
        if length == ends.len() {
            ends.push((*position, i));
        } else {
            ends[length] = (*position, i);
        }
    }
    let mut keep = vec![false; items.len()];
    let mut next = ends.last().map(|(_, index)| *index);
    while let Some(index) = next {
        keep[index] = true;
        next = parents[index];
    }
    keep
}
