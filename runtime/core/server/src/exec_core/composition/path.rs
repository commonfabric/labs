//! Limits the reads of instances that show each other.

use crate::resolve::Identifier;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

/// The number of references that one path follows.
const REFERENCES: usize = 12;
/// How often a read composes the same instance after it has met a cycle.
const REPEATS: usize = 16;

/// What the paths of one read have in common.
#[derive(Default)]
pub(crate) struct Reads {
    cyclic: Cell<bool>,
    composed: RefCell<BTreeMap<Identifier, usize>>,
}

/// The instances from the one that a session reads to the one that is being
/// composed.
pub(crate) struct ReadPath<'a> {
    instance: Identifier,
    parent: Option<&'a ReadPath<'a>>,
    depth: usize,
    reads: &'a Reads,
}

impl<'a> ReadPath<'a> {
    pub fn new(instance: Identifier, reads: &'a Reads) -> Self {
        Self {
            instance,
            parent: None,
            depth: 0,
            reads,
        }
    }

    /// Follows a reference to another instance (XSPACE-59). The reader takes
    /// the instance as unavailable when it is already on the path or the path
    /// is too long.
    ///
    /// Instances that show each other have far more paths than members. Once a
    /// read has met a cycle, it therefore composes each instance a limited
    /// number of times. The first two references of a path are always
    /// followed.
    pub fn enter(&'a self, instance: Identifier) -> Option<Self> {
        let mut above = Some(self);
        while let Some(path) = above {
            if path.instance == instance {
                self.reads.cyclic.set(true);
                return None;
            }
            above = path.parent;
        }
        let mut composed = self.reads.composed.borrow_mut();
        let count = composed.entry(instance).or_default();
        if self.is_full() || self.depth > 1 && self.reads.cyclic.get() && *count >= REPEATS {
            return None;
        }
        *count += 1;
        Some(Self {
            instance,
            parent: Some(self),
            depth: self.depth + 1,
            reads: self.reads,
        })
    }

    /// Continues in a pattern that is mounted inside the same instance.
    pub fn mounted(&self) -> Self {
        Self {
            depth: self.depth + 1,
            ..*self
        }
    }

    /// Starts again at an instance whose own view is shown. Its view reads the
    /// same values inside another page as on its own.
    pub fn alone(&self) -> Self {
        Self {
            parent: None,
            ..*self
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

    /// Follows every reference between `members` instances that all refer to
    /// each other, and returns how many it composed.
    fn compose(path: &ReadPath<'_>, members: u8) -> usize {
        (0..members)
            .filter_map(|n| path.enter([n; 32]))
            .map(|next| 1 + compose(&next, members))
            .sum()
    }

    #[test]
    fn a_path_ends_at_an_instance_that_it_contains_and_at_its_limit() {
        let reads = Reads::default();
        let start = ReadPath::new([0; 32], &reads);
        assert!(start.enter([0; 32]).is_none());
        let first = start.enter([1; 32]).unwrap();
        assert!(first.enter([0; 32]).is_none());
        // An instance that two others refer to is on neither path.
        assert!(first.enter([2; 32]).is_some());
        assert!(start.enter([2; 32]).is_some());
        // A page inside another one can read the page around it.
        assert!(first.alone().enter([1; 32]).is_none());
        assert!(first.alone().enter([0; 32]).is_some());

        fn length(path: &ReadPath<'_>, n: u8) -> u8 {
            path.enter([n; 32])
                .map_or(n - 1, |next| length(&next, n + 1))
        }
        assert_eq!(usize::from(length(&start, 1)), REFERENCES);
    }

    #[test]
    fn a_read_of_a_group_is_bounded_and_follows_two_references_everywhere() {
        let reads = Reads::default();
        let start = ReadPath::new([0; 32], &reads);
        let composed = compose(&start, 20);
        assert!(composed <= 19 * (REPEATS + 19), "{composed}");
        for near in 1..20 {
            let near = start.enter([near; 32]).unwrap();
            assert_eq!(
                (1..20).filter(|n| near.enter([*n; 32]).is_some()).count(),
                18
            );
        }
    }

    #[test]
    fn a_read_without_a_cycle_composes_every_path() {
        let reads = Reads::default();
        let start = ReadPath::new([0; 32], &reads);
        for near in 1..=40 {
            let near = start.enter([near; 32]).unwrap();
            let next = near.enter([50; 32]).unwrap();
            assert!(next.enter([51; 32]).is_some());
        }
    }
}
