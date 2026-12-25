//! Persistent role snapshots for readers outside the space writer (LABEL-110).

use super::{Members, PrincipalId, Role, Subject};
use std::{collections::HashMap, sync::Arc};

/// A radix path has at most 32 steps and at most 256 children per step.
/// A publication copies only the changed principal's path. Sparse suffixes
/// occupy one leaf, even for a space with a single reader.
#[derive(Clone)]
enum Node {
    Leaf(PrincipalId, Role),
    Branch(HashMap<u8, Arc<Node>>),
}

impl Node {
    fn leaves(&self) -> usize {
        match self {
            Self::Leaf(..) => 1,
            Self::Branch(children) => children.values().map(|next| next.leaves()).sum(),
        }
    }

    fn set(slot: &mut Arc<Self>, depth: usize, id: PrincipalId, role: Role) {
        if let Self::Leaf(old, _) = **slot {
            if old == id {
                *slot = Arc::new(Self::Leaf(id, role));
                return;
            }
            *slot = Arc::new(Self::Branch(HashMap::from([(old.0[depth], slot.clone())])));
        }
        let Self::Branch(children) = Arc::make_mut(slot) else {
            unreachable!()
        };
        children
            .entry(id.0[depth])
            .and_modify(|next| Self::set(next, depth + 1, id, role))
            .or_insert_with(|| Arc::new(Self::Leaf(id, role)));
    }

    fn remove(slot: &mut Arc<Self>, depth: usize, id: PrincipalId) -> bool {
        match Arc::make_mut(slot) {
            Self::Leaf(old, _) => *old == id,
            Self::Branch(children) => {
                let byte = id.0[depth];
                if let Some(next) = children.get_mut(&byte)
                    && Self::remove(next, depth + 1, id)
                {
                    children.remove(&byte);
                }
                children.is_empty()
            }
        }
    }
}

/// The two SPACE-15 grants at one publication boundary.
#[derive(Clone, Default)]
pub struct PublishedRoles {
    personal: Option<Arc<Node>>,
    everyone: Option<Role>,
}

impl PublishedRoles {
    /// Captures the initial relation once, under the writer turn.
    pub fn load(members: &Members) -> Option<Self> {
        let mut result = Self::default();
        for entry in members.snapshot()? {
            result.update(entry.member.subject, Some(entry.member.role));
        }
        Some(result)
    }

    /// Whether these are the roles that `members` holds.
    pub fn matches(&self, members: &Members) -> bool {
        let Some(entries) = members.snapshot() else {
            return false;
        };
        let (mut everyone, mut personal) = (None, 0);
        for entry in entries {
            let role = Some(entry.member.role);
            match entry.member.subject {
                Subject::Everyone => everyone = role.map(|r| r.min(Role::Writer)),
                Subject::Principal(id) if self.own(id) == role => personal += 1,
                Subject::Principal(_) => return false,
            }
        }
        everyone == self.everyone && personal == self.personal.as_ref().map_or(0, |n| n.leaves())
    }

    fn own(&self, id: PrincipalId) -> Option<Role> {
        let alone = Self {
            personal: self.personal.clone(),
            everyone: None,
        };
        alone.role(id)
    }

    /// Applies one committed membership delta while preserving older heads.
    pub fn update(&mut self, subject: Subject, role: Option<Role>) {
        match subject {
            Subject::Everyone => self.everyone = role.map(|r| r.min(Role::Writer)),
            Subject::Principal(id) => match (&mut self.personal, role) {
                (Some(root), Some(r)) => Node::set(root, 0, id, r),
                (None, Some(r)) => self.personal = Some(Arc::new(Node::Leaf(id, r))),
                (Some(root), None) => {
                    if Node::remove(root, 0, id) {
                        self.personal = None;
                    }
                }
                _ => {}
            },
        }
    }

    /// Resolves a principal against the same snapshot as the exported rows.
    pub fn role(&self, id: PrincipalId) -> Option<Role> {
        self.lookup(id).0
    }

    /// Returns the decision and the number of radix nodes visited.
    pub fn lookup(&self, id: PrincipalId) -> (Option<Role>, usize) {
        let mut visited = 0;
        let mut node = self.personal.as_deref();
        let mut path = id.0.into_iter();
        while let Some(current) = node {
            visited += 1;
            match current {
                Node::Leaf(key, role) => {
                    return (self.everyone.max((*key == id).then_some(*role)), visited);
                }
                Node::Branch(children) => {
                    node = path.next().and_then(|b| children.get(&b)).map(Arc::as_ref)
                }
            }
        }
        (self.everyone, visited)
    }
}

impl crate::roles::SpaceMembers for PublishedRoles {
    fn role_of(&self, principal: PrincipalId) -> Option<Role> {
        self.role(principal)
    }

    fn everyone_reads(&self) -> bool {
        self.everyone.is_some_and(Role::can_read)
    }
}
