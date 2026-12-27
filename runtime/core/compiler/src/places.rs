//! An allocation can have several names. A record field or array element
//! can in turn name another allocation. Mutating it changes its containers,
//! including containers reached through aliases, but leaves siblings alone.

use std::{
    borrow::Cow,
    cell::Cell,
    collections::{BTreeMap as Map, BTreeSet as Set},
    rc::Rc,
};

use crate::{limits::Budget, resolve::Result};

// Charge a 64-bit identifier or shared reference on every target.
pub(crate) const ENTRY_WORK: usize = 8;

pub(crate) fn fresh_site(next: &Cell<usize>) -> usize {
    let id = next.get();
    next.set(id + 1);
    id
}

/// The possible roots of one value. An unresolved reference can also
/// reach storage outside the known allocations, even after a join.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Allocations {
    pub(crate) ids: Set<usize>,
    pub(crate) all_local: bool,
    // A named external root is known. An unresolved alternative can also
    // select roots absent from ids, even after joining with a named one.
    resolved: bool,
}

impl Allocations {
    /// An absent value contributes no nonlocal receiver to a join.
    pub(crate) fn empty() -> Self {
        Self {
            all_local: true,
            resolved: true,
            ..Self::default()
        }
    }

    pub(crate) fn one(id: usize) -> Self {
        Self {
            ids: Set::from([id]),
            all_local: true,
            resolved: true,
        }
    }

    pub(crate) fn merge(&mut self, other: &Self) -> bool {
        let before = (self.ids.len(), self.all_local, self.resolved);
        self.ids.extend(&other.ids);
        self.all_local &= other.all_local;
        self.resolved &= other.resolved;
        before != (self.ids.len(), self.all_local, self.resolved)
    }

    pub(crate) fn escapes(&self) -> bool {
        !self.all_local || self.ids.is_empty()
    }
}

/// Lowering uses field numbers. The source analysis can use
/// resolved names before those numbers exist. A key or index can select
/// any element of its collection.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Projection<F = u32> {
    Field(F),
    Variant(u32),
    Element,
    Unknown,
}

#[derive(Clone)]
struct Allocation<T, F> {
    contents: Map<Projection<F>, Allocations>,
    // A fork shares the write history until a nonempty trace arrives.
    writes: Rc<Set<T>>,
    // A write of a constant can have an empty trace.
    last_write: usize,
    // The last write that took elements out of this array.
    last_removal: usize,
}

impl<T, F> Default for Allocation<T, F> {
    fn default() -> Self {
        Self {
            contents: Map::new(),
            writes: Rc::default(),
            last_write: 0,
            last_removal: 0,
        }
    }
}

impl<T, F: Ord> Allocation<T, F> {
    /// A computed projection overlaps every stored field. Conversely, a
    /// known field can also contain values stored under a computed name.
    fn overlapping(&self, at: &Projection<F>) -> impl Iterator<Item = &Allocations> {
        let any = matches!(at, Projection::Unknown);
        let exact = if any {
            [None, None]
        } else {
            [
                self.contents.get(at),
                self.contents.get(&Projection::Unknown),
            ]
        };
        exact
            .into_iter()
            .flatten()
            .chain(any.then(|| self.contents.values()).into_iter().flatten())
    }
}

impl<T: Ord + Clone, F> Allocation<T, F> {
    fn merge_writes(&mut self, trace: &Set<T>, file: &str, budget: &mut Budget) -> Result<bool> {
        if trace.is_empty() {
            return Ok(false);
        }
        let before = self.writes.len();
        if Rc::strong_count(&self.writes) > 1 {
            budget.charge(file, ENTRY_WORK * before)?;
        }
        budget.charge(file, ENTRY_WORK * trace.len())?;
        Rc::make_mut(&mut self.writes).extend(trace.iter().cloned());
        Ok(before != self.writes.len())
    }
}

/// The same alias edges carry source observation IDs and lowering traces.
/// The producer decides which observations a write carries.
#[derive(Clone)]
pub(crate) struct Sites<T, F = u32> {
    sites: Map<usize, Allocation<T, F>>,
}

impl<T, F> Default for Sites<T, F> {
    fn default() -> Self {
        Self { sites: Map::new() }
    }
}

impl<T: Ord + Clone, F: Ord + Clone> Sites<T, F> {
    pub(crate) fn store(&mut self, roots: &Allocations, at: Projection<F>, value: &Allocations) {
        for &id in &roots.ids {
            self.sites
                .entry(id)
                .or_default()
                .contents
                .entry(at.clone())
                .or_insert_with(Allocations::empty)
                .merge(value);
        }
    }

    pub(crate) fn project(&self, roots: &Allocations, at: Projection<F>) -> Allocations {
        let mut result = Allocations {
            ids: Set::new(),
            all_local: roots.all_local,
            resolved: roots.resolved,
        };
        for site in roots.ids.iter().filter_map(|id| self.sites.get(id)) {
            for child in site.overlapping(&at) {
                result.merge(child);
            }
        }
        result
    }

    pub(crate) fn writes<'a>(&'a self, roots: &'a Allocations) -> impl Iterator<Item = &'a Set<T>> {
        roots
            .ids
            .iter()
            .filter_map(|id| self.sites.get(id).map(|site| site.writes.as_ref()))
    }

    pub(crate) fn mark(&mut self, id: usize, sequence: usize) {
        self.sites.entry(id).or_default().last_write = sequence;
    }

    pub(crate) fn changed(&self, id: usize, before: usize) -> bool {
        self.sites
            .get(&id)
            .is_some_and(|site| site.last_write > before)
    }

    pub(crate) fn mark_removal(&mut self, roots: &Allocations, sequence: usize) {
        for &id in &roots.ids {
            self.sites.entry(id).or_default().last_removal = sequence;
        }
    }

    pub(crate) fn removed(&self, id: usize, before: usize) -> bool {
        self.sites
            .get(&id)
            .is_some_and(|site| site.last_removal > before)
    }

    pub(crate) fn wrote_capture(
        &self,
        first_local: usize,
        before: usize,
        file: &str,
        budget: &mut Budget,
    ) -> Result<bool> {
        for (_, site) in self.sites.range(..first_local) {
            budget.charge(file, 1)?;
            if site.last_write > before {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Follow incoming edges once, even if an alias cycle reaches the
    /// receiver again. A child does not inherit a write to its container.
    pub(crate) fn mutate(
        &mut self,
        roots: &Allocations,
        trace: &Set<T>,
        sequence: usize,
        file: &str,
        budget: &mut Budget,
    ) -> Result<Set<usize>> {
        self.charge(file, budget)?;
        let mut parents = Map::<usize, Vec<usize>>::new();
        for (&id, site) in &self.sites {
            for &child in site.contents.values().flat_map(|v| &v.ids) {
                parents.entry(child).or_default().push(id);
            }
        }
        let mut affected = roots.ids.clone();
        let mut pending = Vec::from_iter(affected.iter().copied());
        while let Some(id) = pending.pop() {
            if let Some(containers) = parents.get(&id) {
                pending.extend(containers.iter().copied().filter(|&id| affected.insert(id)));
            }
        }
        for &id in &affected {
            let site = self.sites.entry(id).or_default();
            site.last_write = sequence;
            site.merge_writes(trace, file, budget)?;
        }
        Ok(affected)
    }

    /// Charge one visit per heap key and projection, even for empty sets.
    /// Allocation IDs are copied. Shared write traces pay on mutation.
    pub(crate) fn charge(&self, file: &str, budget: &mut Budget) -> Result<()> {
        budget.charge(file, self.sites.len())?;
        for site in self.sites.values() {
            budget.charge(file, site.contents.len())?;
            for value in site.contents.values() {
                budget.charge(file, ENTRY_WORK * value.ids.len())?;
            }
        }
        Ok(())
    }

    /// Return whether another loop pass can propagate new aliases or reads.
    /// Preserve the write sequence for capture checks at the enclosing
    /// boundary. A replay increments it even for the same constant write,
    /// so counting it as growth would prevent the loop from converging.
    pub(crate) fn merge(&mut self, inner: &Self, file: &str, budget: &mut Budget) -> Result<bool> {
        inner.charge(file, budget)?;
        let mut changed = false;
        for (&id, site) in &inner.sites {
            let target = self.sites.entry(id).or_default();
            target.last_write = target.last_write.max(site.last_write);
            target.last_removal = target.last_removal.max(site.last_removal);
            if !Rc::ptr_eq(&target.writes, &site.writes) {
                changed |= target.merge_writes(&site.writes, file, budget)?;
            }
            for (at, value) in &site.contents {
                changed |= target
                    .contents
                    .entry(at.clone())
                    .or_insert_with(Allocations::empty)
                    .merge(value);
            }
        }
        Ok(changed)
    }
}

/// The source analysis creates roots before a lowering frame or a lock
/// exists. Forks share an ID counter so independent locals cannot alias
/// when control rejoins. A known external root denotes one state name.
pub(crate) struct Heap<T, F> {
    next: Rc<Cell<usize>>,
    external: Set<usize>,
    places: Sites<T, F>,
    sequence: usize,
}

impl<T, F> Default for Heap<T, F> {
    fn default() -> Self {
        Self {
            next: Rc::default(),
            external: Set::new(),
            places: Sites::default(),
            sequence: 0,
        }
    }
}

impl<T: Ord + Clone, F: Ord + Clone> Heap<T, F> {
    pub(crate) fn fresh(&mut self, file: &str, budget: &mut Budget) -> Result<Allocations> {
        budget.charge(file, 64)?;
        let id = fresh_site(&self.next);
        self.places.sites.insert(id, Allocation::default());
        Ok(Allocations::one(id))
    }

    pub(crate) fn external(&mut self, file: &str, budget: &mut Budget) -> Result<Allocations> {
        budget.charge(file, ENTRY_WORK)?;
        let mut value = self.fresh(file, budget)?;
        value.all_local = false;
        self.external.extend(&value.ids);
        Ok(value)
    }

    /// A row write freezes the contents of the selected value (PLAN-34).
    /// Copy reachable projections once, even through shared children and
    /// cycles. Only the copy belongs to the staged field (CORE-64).
    pub(crate) fn snapshot(
        &mut self,
        roots: &Allocations,
        selection: &Set<T>,
        file: &str,
        budget: &mut Budget,
    ) -> Result<Allocations> {
        budget.charge(file, 96 + 32 * roots.ids.len())?;
        let root = fresh_site(&self.next);
        let mut copies = Map::<usize, Allocation<T, F>>::new();
        copies
            .entry(root)
            .or_default()
            .merge_writes(selection, file, budget)?;
        let mut remap = Map::new();
        let mut pending = vec![];
        for &id in &roots.ids {
            remap.insert(id, root);
            pending.push(id);
        }
        while let Some(source) = pending.pop() {
            let original = &self.places.sites[&source];
            budget.charge(file, 32 * original.contents.len())?;
            let id = remap[&source];
            if self.external.contains(&source) {
                self.external.insert(id);
            }
            let copy = copies.entry(id).or_default();
            copy.merge_writes(&original.writes, file, budget)?;
            for (key, children) in &original.contents {
                budget.charge(file, ENTRY_WORK * children.ids.len())?;
                let edge = copy
                    .contents
                    .entry(key.clone())
                    .or_insert_with(Allocations::empty);
                edge.all_local &= children.all_local;
                edge.resolved &= children.resolved;
                for &child in &children.ids {
                    let target = match remap.get(&child) {
                        Some(&known) => known,
                        None => {
                            budget.charge(file, 96)?;
                            let new = fresh_site(&self.next);
                            remap.insert(child, new);
                            pending.push(child);
                            new
                        }
                    };
                    edge.ids.insert(target);
                }
            }
        }
        self.places.sites.extend(copies);
        self.external.insert(root);
        Ok(Allocations {
            all_local: false,
            // A fresh row copy gives the known contents a new identity.
            // The copy cannot resolve other possible sources of the value.
            resolved: roots.resolved,
            ..Allocations::one(root)
        })
    }

    /// An unresolved alternative may select any live root. Preserve this
    /// fact on a projection so a subsequent write also escapes.
    fn targets<'a>(
        &self,
        roots: &'a Allocations,
        file: &str,
        budget: &mut Budget,
    ) -> Result<Cow<'a, Allocations>> {
        budget.charge(file, 1 + ENTRY_WORK * roots.ids.len())?;
        if roots.resolved {
            return Ok(Cow::Borrowed(roots));
        }
        budget.charge(file, ENTRY_WORK * self.places.sites.len())?;
        let mut all = roots.clone();
        all.ids.extend(self.places.sites.keys().copied());
        Ok(Cow::Owned(all))
    }

    pub(crate) fn store(
        &mut self,
        roots: &Allocations,
        at: Projection<F>,
        value: &Allocations,
        file: &str,
        budget: &mut Budget,
    ) -> Result<()> {
        let roots = self.targets(roots, file, budget)?;
        let value = self.targets(value, file, budget)?;
        budget.charge(
            file,
            roots
                .ids
                .len()
                .saturating_mul(16 + ENTRY_WORK * value.ids.len()),
        )?;
        self.places.store(&roots, at, &value);
        Ok(())
    }

    pub(crate) fn project(
        &self,
        roots: &Allocations,
        at: Projection<F>,
        file: &str,
        budget: &mut Budget,
    ) -> Result<Allocations> {
        let roots = self.targets(roots, file, budget)?;
        for id in &roots.ids {
            let Some(site) = self.places.sites.get(id) else {
                return Ok(Allocations::default());
            };
            if self.external.contains(id)
                && (at == Projection::Unknown || !site.contents.contains_key(&at))
            {
                return Ok(Allocations::default());
            }
            for child in site.overlapping(&at) {
                budget.charge(file, 1 + ENTRY_WORK * child.ids.len())?;
            }
        }
        Ok(self.places.project(&roots, at))
    }

    pub(crate) fn read(
        &self,
        roots: &Allocations,
        trace: &mut Set<T>,
        file: &str,
        budget: &mut Budget,
    ) -> Result<()> {
        let roots = self.targets(roots, file, budget)?;
        for writes in self.places.writes(&roots) {
            budget.charge(file, ENTRY_WORK * writes.len())?;
            trace.extend(writes.iter().cloned());
        }
        Ok(())
    }

    pub(crate) fn write(
        &mut self,
        roots: &Allocations,
        trace: &Set<T>,
        file: &str,
        budget: &mut Budget,
    ) -> Result<Allocations> {
        let roots = self.targets(roots, file, budget)?;
        self.sequence += 1;
        let ids = self
            .places
            .mutate(&roots, trace, self.sequence, file, budget)?;
        Ok(Allocations {
            all_local: roots.all_local && ids.is_disjoint(&self.external),
            resolved: roots.resolved,
            ids,
        })
    }

    /// An alias carried through a local container can still have a single
    /// external owner. A computed reference may select additional roots.
    pub(crate) fn external_owner(
        &self,
        affected: &Allocations,
        file: &str,
        budget: &mut Budget,
    ) -> Result<Option<usize>> {
        if !affected.resolved {
            return Ok(None);
        }
        budget.charge(file, affected.ids.len())?;
        let mut owners = affected.ids.iter().filter(|id| self.external.contains(id));
        Ok(owners.next().copied().filter(|_| owners.next().is_none()))
    }

    pub(crate) fn fork(&self, file: &str, budget: &mut Budget) -> Result<Self> {
        budget.charge(file, 1 + ENTRY_WORK * self.external.len())?;
        self.places.charge(file, budget)?;
        Ok(Self {
            next: self.next.clone(),
            external: self.external.clone(),
            places: self.places.clone(),
            sequence: self.sequence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Source = Heap<usize, Rc<str>>;
    const FILE: &str = "example.tsx";

    fn field(name: &str) -> Projection<Rc<str>> {
        Projection::Field(name.into())
    }

    fn reads(heap: &Source, roots: &Allocations) -> Result<Set<usize>> {
        let mut result = Set::new();
        heap.read(roots, &mut result, FILE, &mut Budget(4096))?;
        Ok(result)
    }

    #[test]
    fn an_array_mutation_reaches_its_containers_and_spares_siblings() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(8192);
        let row = heap.external(FILE, b)?;
        let list = heap.fresh(FILE, b)?;
        let sibling = heap.fresh(FILE, b)?;
        let first = heap.fresh(FILE, b)?;
        let last = heap.fresh(FILE, b)?;
        heap.store(&row, field("list"), &list, FILE, b)?;
        heap.store(&row, field("other"), &sibling, FILE, b)?;
        heap.store(&list, Projection::Element, &first, FILE, b)?;
        heap.store(&list, Projection::Element, &last, FILE, b)?;
        // A cycle must not cause unbounded traversal of incoming edges.
        heap.store(&first, field("back"), &list, FILE, b)?;
        let item = heap.project(&list, Projection::Element, FILE, b)?;
        let affected = heap.write(&item, &[3].into(), FILE, b)?;
        assert!(affected.escapes());
        for alias in [&first, &last, &list, &row] {
            assert_eq!(reads(&heap, alias)?, [3].into());
        }
        assert!(reads(&heap, &sibling)?.is_empty());
        Ok(())
    }

    #[test]
    fn computed_fields_overlap_in_both_directions() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(8192);
        let row = heap.fresh(FILE, b)?;
        let left = heap.fresh(FILE, b)?;
        let right = heap.fresh(FILE, b)?;
        let computed = heap.fresh(FILE, b)?;
        heap.store(&row, field("left"), &left, FILE, b)?;
        heap.store(&row, field("right"), &right, FILE, b)?;
        heap.store(&row, Projection::Unknown, &computed, FILE, b)?;
        let known = heap.project(&row, field("left"), FILE, b)?;
        assert!(!heap.write(&known, &[1].into(), FILE, b)?.escapes());
        assert_eq!(reads(&heap, &computed)?, [1].into());
        assert!(reads(&heap, &right)?.is_empty());
        let any = heap.project(&row, Projection::Unknown, FILE, b)?;
        heap.write(&any, &[2].into(), FILE, b)?;
        assert_eq!(reads(&heap, &left)?, [1, 2].into());
        assert_eq!(reads(&heap, &right)?, [2].into());
        Ok(())
    }

    #[test]
    fn an_unresolved_reference_stays_unresolved_after_a_join() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(8192);
        let mut x = heap.external(FILE, b)?;
        let y = heap.external(FILE, b)?;
        assert!(heap.write(&x, &[1].into(), FILE, b)?.escapes());
        assert!(reads(&heap, &y)?.is_empty());
        let unknown = heap.project(&x, field("missing"), FILE, b)?;
        assert!(x.merge(&unknown));
        assert!(heap.write(&x, &[2].into(), FILE, b)?.escapes());
        assert_eq!(reads(&heap, &y)?, [2].into());
        Ok(())
    }

    #[test]
    fn staging_an_unresolved_choice_does_not_prove_a_unique_owner() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(8192);
        let other = heap.external(FILE, b)?;
        let mut choice = heap.fresh(FILE, b)?;
        let missing = heap.project(&other, field("missing"), FILE, b)?;
        choice.merge(&missing);
        let staged = heap.snapshot(&choice, &[1].into(), FILE, b)?;
        let affected = heap.write(&staged, &[2].into(), FILE, b)?;
        assert!(affected.escapes());
        assert_eq!(heap.external_owner(&affected, FILE, b)?, None);
        assert_eq!(reads(&heap, &other)?, [2].into());
        assert_eq!(reads(&heap, &staged)?, [1, 2].into());
        Ok(())
    }

    #[test]
    fn branches_share_captures_and_separate_local_allocations() -> Result<()> {
        let mut parent = Source::default();
        let b = &mut Budget(8192);
        let captured = parent.fresh(FILE, b)?;
        parent.write(&captured, &[1].into(), FILE, b)?;
        let mut arm = parent.fork(FILE, b)?;
        let left = arm.fresh(FILE, b)?;
        let right = parent.fresh(FILE, b)?;
        assert!(left.ids.is_disjoint(&right.ids));
        arm.write(&captured, &[2].into(), FILE, b)?;
        assert_eq!(reads(&parent, &captured)?, [1].into());
        assert_eq!(reads(&arm, &captured)?, [1, 2].into());
        assert!(parent.places.merge(&arm.places, FILE, b)?);
        assert_eq!(reads(&parent, &captured)?, [1, 2].into());
        assert!(!parent.places.merge(&arm.places, FILE, b)?);
        Ok(())
    }

    #[test]
    fn a_constant_write_crosses_a_join_without_restarting_the_loop() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(4096);
        let captured = heap.fresh(FILE, b)?;
        let boundary = heap.next.get();
        for _ in 0..2 {
            let before = heap.sequence;
            let mut body = heap.fork(FILE, b)?;
            body.write(&captured, &Set::new(), FILE, b)?;
            assert!(!heap.places.merge(&body.places, FILE, b)?);
            assert!(heap.places.wrote_capture(boundary, before, FILE, b)?);
            heap.sequence = body.sequence;
        }
        Ok(())
    }

    #[test]
    fn a_constant_write_still_invalidates_a_captured_value() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(4096);
        let captured = heap.fresh(FILE, b)?;
        let boundary = heap.next.get();
        let local = heap.fresh(FILE, b)?;
        heap.write(&local, &Set::new(), FILE, b)?;
        assert!(!heap.places.wrote_capture(boundary, 0, FILE, b)?);
        heap.write(&captured, &Set::new(), FILE, b)?;
        assert!(heap.places.wrote_capture(boundary, 0, FILE, b)?);
        assert!(
            !heap
                .places
                .wrote_capture(boundary, heap.sequence, FILE, b)?
        );
        Ok(())
    }

    #[test]
    fn insufficient_work_stops_edge_and_trace_copies() -> Result<()> {
        let mut heap = Source::default();
        let b = &mut Budget(4096);
        let root = heap.fresh(FILE, b)?;
        let mut children = Allocations::empty();
        for _ in 0..16 {
            children.merge(&heap.fresh(FILE, b)?);
        }
        let error = heap
            .store(
                &root,
                Projection::Element,
                &children,
                FILE,
                &mut Budget(160),
            )
            .unwrap_err();
        assert_eq!(error.rule, "D16");
        assert_eq!(
            heap.project(&root, Projection::Element, FILE, b)?,
            Allocations::empty()
        );
        heap.store(&root, Projection::Element, &children, FILE, b)?;
        let error = heap
            .project(&root, Projection::Element, FILE, &mut Budget(32))
            .unwrap_err();
        assert_eq!(error.rule, "D16");
        let error = heap
            .write(&root, &(0..32).collect(), FILE, &mut Budget(256))
            .unwrap_err();
        assert_eq!(error.rule, "D16");
        assert_eq!(error.file, FILE);
        assert!(reads(&heap, &root)?.is_empty());
        Ok(())
    }
}
