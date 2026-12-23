//! Limits the reads of instances that show each other.

use crate::resolve::Identifier;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

/// The number of references that one path follows.
const REFERENCES: usize = 12;
/// How often a page composes the same instance after it has met a cycle.
const REPEATS: usize = 16;
/// How many instances one read composes beyond the first two references of
/// each path. The index is the number of references from the page to the
/// instance that refers, so the references of a page itself come first.
const COMPOSED: [usize; 3] = [4096, 2048, 1024];

/// What the paths inside one page have in common.
#[derive(Default)]
struct Page {
    cyclic: Cell<bool>,
    composed: RefCell<BTreeMap<Identifier, usize>>,
}

/// The instances from the one that a session reads to the one that is being
/// composed.
#[derive(Clone)]
pub(crate) struct ReadPath<'a> {
    instance: Identifier,
    parent: Option<&'a ReadPath<'a>>,
    /// References and mounts since the start of the read.
    depth: usize,
    /// References since the start of the page.
    distance: usize,
    page: Rc<Page>,
    /// What the whole read has composed beyond the first two references.
    composed: Rc<Cell<usize>>,
}

impl<'a> ReadPath<'a> {
    pub fn new(instance: Identifier) -> Self {
        Self {
            instance,
            parent: None,
            depth: 0,
            distance: 0,
            page: Default::default(),
            composed: Default::default(),
        }
    }

    /// Follows a reference to another instance (XSPACE-59). The reader takes
    /// the instance as unavailable when it is already on the path, the path is
    /// too long or the read has composed too much.
    ///
    /// Instances that show each other have far more paths than members. Once a
    /// page has met a cycle, it therefore composes each instance a limited
    /// number of times. The first two references of a path are always
    /// followed.
    pub fn enter(&'a self, instance: Identifier) -> Option<Self> {
        let mut above = Some(self);
        while let Some(path) = above {
            if path.instance == instance {
                self.page.cyclic.set(true);
                return None;
            }
            above = path.parent;
        }
        if self.is_full() {
            return None;
        }
        let mut repeats = self.page.composed.borrow_mut();
        let repeats = repeats.entry(instance).or_default();
        if self.depth > 1 {
            let limit = COMPOSED[self.distance.min(COMPOSED.len() - 1)];
            if self.composed.get() >= limit
                || self.distance > 1 && self.page.cyclic.get() && *repeats >= REPEATS
            {
                return None;
            }
            self.composed.set(self.composed.get() + 1);
        }
        *repeats += 1;
        #[cfg(feature = "measure")]
        crate::directory::measurement::record(
            crate::directory::measurement::Observation::Composed(instance),
        );
        Some(Self {
            instance,
            parent: Some(self),
            depth: self.depth + 1,
            distance: self.distance + 1,
            ..self.clone()
        })
    }

    /// Continues in a pattern that is mounted inside the same instance.
    pub fn mounted(&self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self.clone()
        }
    }

    /// Starts again at an instance whose own view is shown. Its view reads the
    /// same values inside another page as on its own, within the limits of the
    /// whole read.
    pub fn alone(&self) -> Self {
        Self {
            parent: None,
            distance: 0,
            page: Default::default(),
            ..self.clone()
        }
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn is_full(&self) -> bool {
        self.depth >= REFERENCES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: usize) -> Identifier {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&n.to_le_bytes());
        id
    }

    /// Follows every reference between `members` instances that all refer to
    /// each other, and returns how many it composed.
    fn compose(path: &ReadPath<'_>, members: usize) -> usize {
        (0..members)
            .filter_map(|n| path.enter(id(n)))
            .map(|next| 1 + compose(&next, members))
            .sum()
    }

    #[test]
    fn a_path_ends_at_an_instance_that_it_contains_and_at_its_limit() {
        let start = ReadPath::new(id(0));
        assert!(start.enter(id(0)).is_none());
        let first = start.enter(id(1)).unwrap();
        assert!(first.enter(id(0)).is_none());
        // An instance that two others refer to is on neither path.
        assert!(first.enter(id(2)).is_some());
        assert!(start.enter(id(2)).is_some());
        // A page inside another one can read the page around it.
        assert!(first.alone().enter(id(1)).is_none());
        assert!(first.alone().enter(id(0)).is_some());

        fn length(path: &ReadPath<'_>, n: usize) -> usize {
            path.enter(id(n)).map_or(n - 1, |next| length(&next, n + 1))
        }
        assert_eq!(length(&start, 1), REFERENCES);
    }

    #[test]
    fn a_page_of_a_group_is_bounded_and_follows_two_references_everywhere() {
        let start = ReadPath::new(id(0));
        let composed = compose(&start, 20);
        assert!(composed <= 19 * (REPEATS + 19), "{composed}");
        for near in 1..20 {
            let near = start.enter(id(near)).unwrap();
            assert_eq!((1..20).filter(|n| near.enter(id(*n)).is_some()).count(), 18);
        }
    }

    /// Each of the pages lists all of them. They are inside a list that is
    /// itself mounted.
    #[test]
    fn every_page_inside_another_one_shows_what_it_refers_to() {
        const PAGES: usize = 40;
        let board = ReadPath::new(id(100));
        let list = board.mounted().mounted();
        for page in 0..PAGES {
            let shown = list.enter(id(page)).unwrap().alone();
            for near in (0..PAGES).filter(|near| *near != page) {
                let near = shown.enter(id(near)).unwrap();
                compose(&near, PAGES);
            }
        }
        assert!(list.composed.get() <= COMPOSED[0]);
    }

    /// Without a cycle, layers that each refer to all of the next one have far
    /// more paths than instances too.
    #[test]
    fn a_read_of_many_layers_is_bounded_and_keeps_the_first_references() {
        fn layers(path: &ReadPath<'_>, layer: usize) -> usize {
            (0..3)
                .filter_map(|n| path.enter(id(10 * layer + n)))
                .map(|next| 1 + layers(&next, layer + 1))
                .sum()
        }
        let start = ReadPath::new(id(0));
        // The twelfth layer alone has 3^12 paths.
        assert_eq!(layers(&start, 1), 3 + 9 + COMPOSED[2]);
        // Every page inside this one still starts with its own references.
        let first = start.enter(id(1000)).unwrap();
        let second = first.enter(id(1001)).unwrap();
        assert!(second.enter(id(1002)).is_none());
        let page = second.alone();
        let own = page.enter(id(1002)).unwrap();
        assert!(own.enter(id(1003)).is_some());
    }

    #[test]
    fn a_read_without_a_cycle_composes_an_instance_on_every_path() {
        let start = ReadPath::new(id(0));
        for near in 1..=40 {
            let near = start.enter(id(near)).unwrap();
            let next = near.enter(id(50)).unwrap();
            assert!(next.enter(id(51)).is_some());
        }
    }
}
