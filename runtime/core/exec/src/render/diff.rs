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
        let mut set_hole = |hole, value| {
            batch.changes.push(Change::SetHole {
                instance: instance.clone(),
                hole,
                value,
            })
        };
        for (&hole, value) in &node.holes {
            if state.holes.get(&hole).is_none_or(|old| old != value) {
                set_hole(hole, value.clone());
            }
        }
        for (&hole, value) in &state.holes {
            if !node.holes.contains_key(&hole) {
                set_hole(hole, Datum::new(Value::Undefined, value.label.clone()));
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
        mut desired: Vec<(Id, Node)>,
        batch: &mut RenderBatch,
    ) -> Result<Vec<(Id, Mounted)>, Refusal> {
        // Index the desired keys once. Keep the mounts in desired
        // order so the reverse pass can move them directly into the result.
        let mut positions = crate::Positions::with_capacity(desired.len());
        for (i, (key, _)) in desired.iter().enumerate() {
            crate::position(&mut positions, *key, i);
        }
        let mut retained = Vec::with_capacity(desired.len());
        retained.resize_with(desired.len(), || None);
        for (position, (key, mounted)) in current.into_iter().enumerate() {
            if let Some(&i) = positions.get(&key) {
                retained[i] = Some((position, mounted));
            } else {
                batch.changes.push(Change::ListRemove {
                    list: list.clone(),
                    key,
                });
            }
        }
        let keep = increasing(&retained);
        let mut before = None;
        let mut result = Vec::with_capacity(desired.len());
        while let Some((key, node)) = desired.pop() {
            let old = retained.pop().expect("One position per desired mount");
            let i = desired.len();
            let (mounted, insert) = if let Some((_, mounted)) = old {
                if !keep[i] {
                    batch.changes.push(Change::ListMove {
                        list: list.clone(),
                        key,
                        before,
                    });
                }
                (mounted, None)
            } else {
                let mounted =
                    self.mount(plan, node.template, Parent::ListItem(list.clone()), batch)?;
                let InstanceRef::Explicit(item) = mounted.instance else {
                    unreachable!("list item mount")
                };
                (mounted, Some(item))
            };
            let mounted = self.update(plan, mounted, node, batch)?;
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
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn increasing(items: &[Option<(usize, Mounted)>]) -> Vec<bool> {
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
