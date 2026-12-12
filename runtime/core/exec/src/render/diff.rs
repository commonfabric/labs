//! Stable mount identities and ordered-list changes.

use super::*;

#[derive(Clone)]
pub(crate) struct Mounted {
    pub instance: InstanceRef,
    pub plan: PlanHash,
    pub template: TemplateId,
    pub row: Option<OutputRow>,
    holes: PlanTable<HoleId, Datum>,
    regions: Vec<(Option<u32>, Option<Mounted>)>,
    lists: Vec<Vec<(Id, Mounted)>>,
    slots: Vec<Slot>,
}

impl Mounted {
    pub fn rekey(&mut self, from: Id, to: Id, batch: &mut RenderBatch) {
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
                batch.changes.push(Change::Rekey {
                    list: ListRef {
                        instance: self.instance.clone(),
                        list: ordinal as u32,
                    },
                    from,
                    to,
                });
            }
            for (_, child) in list {
                child.rekey(from, to, batch);
            }
        }
        for (_, child) in &mut self.regions {
            if let Some(child) = child {
                child.rekey(from, to, batch);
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

    pub fn find(&self, instance: &InstanceRef) -> Option<&Self> {
        if &self.instance == instance {
            return Some(self);
        }
        self.children().find_map(|child| child.find(instance))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Renderer {
    next_id: u32,
    registered: BTreeSet<(PlanHash, TemplateId)>,
}

impl Renderer {
    pub fn diff(
        &mut self,
        current: &mut Option<Mounted>,
        scene: Scene,
        batch: &mut RenderBatch,
    ) -> Result<(), Refusal> {
        let Scene {
            plan,
            root,
            registrations,
        } = scene;
        if current.as_ref().is_some_and(|mount| {
            root.as_ref()
                .is_none_or(|root| mount.plan != plan || mount.template != root.template)
        }) {
            Self::remove(current, batch);
        }
        for (id, registration) in registrations {
            if self.registered.insert((plan, id)) {
                batch.templates.push(registration);
            }
        }
        if let Some(node) = root {
            let mount = if let Some(current) = current.take() {
                current
            } else {
                self.mount(plan, node.template, Parent::Root, batch)?
            };
            *current = Some(self.update(plan, mount, node, batch)?);
        }
        Ok(())
    }

    pub fn remove(current: &mut Option<Mounted>, batch: &mut RenderBatch) {
        if let Some(current) = current.take() {
            batch.changes.push(Change::Unmount {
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
    ) -> Result<Mounted, Refusal> {
        self.next_id = self.next_id.checked_add(1).ok_or(Refusal::Limit)?;
        let instance = self.next_id;
        batch.changes.push(Change::Mount {
            instance,
            plan,
            template,
            parent,
        });
        Ok(Mounted::empty(
            InstanceRef::Explicit(instance),
            plan,
            template,
        ))
    }

    fn update(
        &mut self,
        plan: PlanHash,
        mut state: Mounted,
        node: Node,
        batch: &mut RenderBatch,
    ) -> Result<Mounted, Refusal> {
        let instance = &state.instance;
        for (&hole, value) in &node.holes {
            if state.holes.get(&hole).is_none_or(|old| old != value) {
                batch.changes.push(Change::SetHole {
                    instance: instance.clone(),
                    hole,
                    value: value.clone(),
                });
            }
        }
        for (&hole, value) in &state.holes {
            if !node.holes.contains_key(&hole) {
                batch.changes.push(Change::SetHole {
                    instance: instance.clone(),
                    hole,
                    value: Datum::new(Value::Undefined, value.label.clone()),
                });
            }
        }
        let mut old_regions = state.regions.into_iter();
        let mut regions = Vec::with_capacity(node.regions.len());
        for (index, (arm, node)) in node.regions.into_iter().enumerate() {
            let region = index as u32;
            let previous = old_regions.next();
            let changed = previous.as_ref().is_none_or(|(before, _)| *before != arm);
            if changed {
                batch.changes.push(Change::SetRegion {
                    instance: instance.clone(),
                    region,
                    arm,
                });
            }
            let child = if let Some(node) = node {
                let mounted = previous
                    .filter(|_| !changed)
                    .and_then(|(_, mount)| mount)
                    .unwrap_or_else(|| {
                        Mounted::empty(
                            InstanceRef::Region(Box::new(instance.clone()), region),
                            plan,
                            node.template,
                        )
                    });
                Some(self.update(plan, mounted, node, batch)?)
            } else {
                None
            };
            regions.push((arm, child));
        }
        let mut old_lists = state.lists.into_iter();
        let mut lists = Vec::with_capacity(node.lists.len());
        for (index, desired) in node.lists.into_iter().enumerate() {
            let list = ListRef {
                instance: instance.clone(),
                list: index as u32,
            };
            lists.push(self.list(
                plan,
                &list,
                old_lists.next().unwrap_or_default(),
                desired,
                batch,
            )?);
        }
        state.row = node.row;
        state.holes = node.holes;
        state.regions = regions;
        state.lists = lists;
        state.slots = node.slots;
        Ok(state)
    }

    fn list(
        &mut self,
        plan: PlanHash,
        list: &ListRef,
        current: Vec<(Id, Mounted)>,
        desired: Vec<(Id, Node)>,
        batch: &mut RenderBatch,
    ) -> Result<Vec<(Id, Mounted)>, Refusal> {
        let keys: BTreeSet<_> = desired.iter().map(|(key, _)| *key).collect();
        let mut previous = BTreeMap::new();
        for (position, (key, mounted)) in current.into_iter().enumerate() {
            if keys.contains(&key) {
                previous.insert(key, (position, mounted));
            } else {
                batch.changes.push(Change::ListRemove {
                    list: list.clone(),
                    key,
                });
            }
        }
        let keep = increasing(
            desired
                .iter()
                .filter_map(|(key, _)| previous.get(key).map(|(index, _)| (*index, *key))),
        );
        let mut before = None;
        let mut result = Vec::with_capacity(desired.len());
        for (key, node) in desired.into_iter().rev() {
            let mounted = if let Some((_, mounted)) = previous.remove(&key) {
                if !keep.contains(&key) {
                    batch.changes.push(Change::ListMove {
                        list: list.clone(),
                        key,
                        before,
                    });
                }
                self.update(plan, mounted, node, batch)?
            } else {
                let mounted =
                    self.mount(plan, node.template, Parent::ListItem(list.clone()), batch)?;
                let InstanceRef::Explicit(item) = mounted.instance else {
                    unreachable!("list item mount")
                };
                let mounted = self.update(plan, mounted, node, batch)?;
                batch.changes.push(Change::ListInsert {
                    list: list.clone(),
                    key,
                    before,
                    item,
                });
                mounted
            };
            before = Some(key);
            result.push((key, mounted));
        }
        result.reverse();
        Ok(result)
    }
}

impl Mounted {
    fn empty(instance: InstanceRef, plan: PlanHash, template: TemplateId) -> Self {
        Self {
            instance,
            plan,
            template,
            row: None,
            holes: PlanTable::new(),
            regions: Vec::new(),
            lists: Vec::new(),
            slots: Vec::new(),
        }
    }
}

/// Retains a longest subsequence already in order, minimizing list moves.
fn increasing(items: impl Iterator<Item = (usize, Id)>) -> BTreeSet<Id> {
    let mut ends = Vec::<(usize, usize)>::new();
    let mut nodes = Vec::new();
    for (position, key) in items {
        let length = ends.partition_point(|(end, _)| *end < position);
        let parent = length.checked_sub(1).map(|index| ends[index].1);
        let index = nodes.len();
        nodes.push((key, parent));
        if length == ends.len() {
            ends.push((position, index));
        } else {
            ends[length] = (position, index);
        }
    }
    let mut keep = BTreeSet::new();
    let mut next = ends.last().map(|(_, index)| *index);
    while let Some(index) = next {
        let (key, parent) = nodes[index];
        keep.insert(key);
        next = parent;
    }
    keep
}
