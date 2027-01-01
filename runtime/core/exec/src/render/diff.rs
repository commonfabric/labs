//! Stable mount identities and ordered-list changes.

use std::cell::RefCell;

use commonfabric_core_ir::identity::content_hash;

use super::*;

/// The hashes of the texts that the person entered in the text fields of a page.
/// A field is often given back what it has sent, and that text is still the
/// person's own.
pub(crate) type Typed = Rc<RefCell<crate::Seen<[u8; 32]>>>;

/// What a text field was given since it was created.
#[derive(Clone)]
pub(crate) struct Given {
    pub hole: HoleId,
    /// The labels of all these values, and whether each one labels some text.
    pub labels: Vec<(TimedLabel, bool)>,
    /// Every value was empty or a text that the person had entered.
    pub entered: bool,
}

impl Given {
    fn add(&mut self, mut value: &Datum, typed: &Typed) {
        loop {
            let text = match &*value.value {
                Value::Text(text) => !text.index_key().is_empty(),
                _ => false,
            };
            let entry = (value.label.clone(), text);
            if !self.labels.contains(&entry) {
                self.labels.push(entry);
            }
            match &*value.value {
                Value::Some(inner) => value = inner,
                Value::Text(shown) => {
                    self.entered &= !text || typed.borrow().contains(&text_hash(shown));
                    return;
                }
                Value::Undefined => return,
                _ => {
                    self.entered = false;
                    return;
                }
            }
        }
    }
}

/// Nobody can write another text with this hash, so a text that has it is the
/// one that the person entered.
pub(crate) fn text_hash(text: &Text) -> [u8; 32] {
    content_hash(text.index_key())
}

#[derive(Clone)]
pub(crate) struct Mounted {
    /// Two successive arms can have the same implicit address, row and template.
    pub arm: Option<Rc<()>>,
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
    condition: Option<TimedLabel>,
    retained: Box<[TimedLabel]>,
    given: Vec<Given>,
}

/// Whether a template that is painted now shows the same as an earlier one.
pub(crate) type Same<'a> = &'a dyn Fn(&Mounted, &Mounted) -> bool;

impl Mounted {
    /// A root can appear or disappear while a press waits in another view.
    pub(crate) fn root_changed(new: Option<&Self>, old: Option<&Self>) -> bool {
        match (new, old) {
            (Some(new), Some(old)) => new.changed(old),
            (None, None) => false,
            _ => true,
        }
    }

    /// Compares the inputs to a gesture, including labels on shared values
    /// and rows that supply arguments without supplying a visible hole.
    pub(crate) fn changed(&self, old: &Self) -> bool {
        if std::ptr::eq(self, old) {
            return false;
        }
        self.instance != old.instance
            || self.plan != old.plan
            || self.template != old.template
            || self.row.as_ref().map(|r| (r.id, &r.record))
                != old.row.as_ref().map(|r| (r.id, &r.record))
            || self.holes != old.holes
            || self.condition != old.condition
            || self.retained != old.retained
            || self
                .regions
                .iter()
                .map(|r| (r.0, r.1.is_some()))
                .ne(old.regions.iter().map(|r| (r.0, r.1.is_some())))
            || self
                .lists
                .iter()
                .map(Vec::len)
                .ne(old.lists.iter().map(Vec::len))
            || self
                .children()
                .zip(old.children())
                .any(|(a, b)| a.changed(b))
    }

    pub fn rekey(&mut self, from: Id, to: Id, changes: &mut Vec<Change>) {
        if from == to {
            return;
        }
        if let Some(row) = &mut self.row
            && row.id == from
        {
            row.id = to;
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

    /// Keeps the templates that `now` has at the same place, if they show the same
    /// by `same`. One around them stays without its values. Returns whether
    /// anything stays.
    pub(crate) fn keep(
        &mut self,
        now: &crate::PlanTable<&InstanceRef, &Self>,
        same: Same<'_>,
    ) -> bool {
        for (_, child) in &mut self.regions {
            child.take_if(|child| !child.keep(now, same));
        }
        for list in &mut self.lists {
            list.retain_mut(|(_, child)| child.keep(now, same));
        }
        if now.get(&self.instance).is_some_and(|now| same(now, self)) {
            return true;
        }
        // The label of the row still counts for what is inside.
        if let Some(row) = self.row.take() {
            let retained = std::mem::take(&mut self.retained).into_vec();
            self.retained = retained.into_iter().chain([row.record.label]).collect();
        }
        self.holes = Default::default();
        self.given.clear();
        // No page has this arm, so no gesture on this template itself counts.
        self.arm = Some(Rc::new(()));
        self.children().next().is_some()
    }

    pub(crate) fn collect_nodes<'a>(&'a self, nodes: &mut Vec<(&'a InstanceRef, &'a Self)>) {
        nodes.push((&self.instance, self));
        for child in self.children() {
            child.collect_nodes(nodes);
        }
    }

    /// Adds the templates from this one down to `instance`, or none if this one
    /// does not contain it.
    pub fn trail<'a>(&'a self, instance: &InstanceRef, trail: &mut Vec<&'a Self>) -> bool {
        trail.push(self);
        if self.instance == *instance || self.children().any(|c| c.trail(instance, trail)) {
            return true;
        }
        trail.pop();
        false
    }

    /// The labels of the row and condition that make this template visible,
    /// including those of confirmed ancestors retained during prediction.
    pub fn presence(&self) -> impl Iterator<Item = &TimedLabel> {
        let row = self.row.as_ref().map(|row| &row.record.label);
        self.condition.iter().chain(row).chain(&self.retained)
    }

    pub fn shown(&self, hole: HoleId) -> Option<&Datum> {
        self.holes.get(&hole)
    }

    pub fn values(&self) -> impl Iterator<Item = &Datum> {
        self.holes.values()
    }

    pub fn region(&self, index: usize) -> Option<&Self> {
        self.regions.get(index)?.1.as_ref()
    }

    pub fn items(&self, list: usize) -> impl Iterator<Item = &Self> {
        self.lists
            .get(list)
            .into_iter()
            .flatten()
            .map(|(_, item)| item)
    }

    /// What a text field was given, if a hole fills it.
    pub fn given(&self, hole: HoleId) -> Option<&Given> {
        self.given.iter().find(|given| given.hole == hole)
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
    pub typed: Typed,
}

impl Renderer {
    /// Keep local child IDs disjoint from externally mounted ancestors.
    pub(super) fn reserve_below(&mut self, first: u32) {
        self.next_id = self.next_id.max(first.saturating_sub(1));
    }

    pub fn diff(
        &mut self,
        subscription: u32,
        current: &mut Option<Mounted>,
        scene: Scene,
        batch: &mut RenderBatch,
    ) -> Result<(), Refusal> {
        *current = self.render(subscription, current.as_ref(), scene, batch)?;
        Ok(())
    }

    /// Builds the next mount tree while the caller retains the last
    /// published tree for event routing and rollback.
    pub(crate) fn render(
        &mut self,
        subscription: u32,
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
            None => self.mount(plan, node.template, Parent::Root(subscription), batch)?,
        };
        self.update(plan, instance, previous, node, batch).map(Some)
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
        let given = self.given(previous, &node);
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
                let old = previous
                    .filter(|_| !changed)
                    .and_then(|(_, mount)| mount.as_ref());
                let child = InstanceRef::Region(Box::new(instance.clone()), region);
                Some(self.update(plan, child, old, node, batch)?)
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
        let arm = match instance {
            InstanceRef::Region(..) => {
                Some(previous.and_then(|old| old.arm.clone()).unwrap_or_default())
            }
            InstanceRef::Explicit(_) => None,
        };
        Ok(Mounted {
            arm,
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
            condition: node.condition,
            retained: node.retained,
            given,
        })
    }

    /// Adds the present values of the text fields to what they were given before.
    fn given(&self, previous: Option<&Mounted>, node: &Node) -> Vec<Given> {
        let given = node.texts.iter().map(|&hole| {
            let old = previous.and_then(|old| old.given(hole));
            let mut given = old.cloned().unwrap_or_else(|| Given {
                hole,
                labels: Vec::new(),
                entered: true,
            });
            if let Some(value) = node.holes.get(&hole)
                && (old.is_none() || previous.and_then(|old| old.shown(hole)) != Some(value))
            {
                given.add(value, &self.typed);
            }
            given
        });
        given.collect()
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
            let mounted = self.update(plan, instance, old.map(|(_, mount)| mount), node, batch)?;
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
