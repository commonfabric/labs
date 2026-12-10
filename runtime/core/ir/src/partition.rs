//! Resolves declared relation scopes against authenticated session context.

use std::collections::BTreeMap;

/// The scope declared for a relation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Space,
    User,
    Session,
}

/// The partition of one admitted actor's relation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Partition<'a> {
    Space {
        space: &'a str,
    },
    User {
        space: &'a str,
        actor: &'a str,
    },
    Session {
        space: &'a str,
        actor: &'a str,
        session: &'a str,
    },
}

/// Context that the host derives from an authenticated session.
pub struct AuthenticatedScope<'a> {
    space: &'a str,
    actor: &'a str,
    session: &'a str,
}

impl<'a> AuthenticatedScope<'a> {
    /// Builds a context from the already-authenticated host identity.
    pub fn new(space: &'a str, actor: &'a str, session: &'a str) -> Self {
        Self {
            space,
            actor,
            session,
        }
    }

    /// Resolves a relation's declared partition without event-supplied identity.
    pub fn partition(&self, scope: Scope) -> Partition<'a> {
        match scope {
            Scope::Space => Partition::Space { space: self.space },
            Scope::User => Partition::User {
                space: self.space,
                actor: self.actor,
            },
            Scope::Session => Partition::Session {
                space: self.space,
                actor: self.actor,
                session: self.session,
            },
        }
    }
}

/// A single client session's in-memory row state and local sequence.
pub struct SessionRows<V> {
    values: BTreeMap<String, V>,
    revision: u64,
}

impl<V> Default for SessionRows<V> {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            revision: 0,
        }
    }
}

impl<V: PartialEq> SessionRows<V> {
    /// Returns this session's most recent state revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Shows one row from this client session.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.values.get(key)
    }

    /// Stores a value in this session and reports false if the sequence is exhausted.
    pub fn put(&mut self, key: String, value: V) -> bool {
        if self.values.get(&key) == Some(&value) {
            return true;
        }
        let Some(next) = self.revision.checked_add(1) else {
            return false;
        };
        self.values.insert(key, value);
        self.revision = next;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_partitions_follow_actor_but_session_partitions_follow_tabs() {
        let first = AuthenticatedScope::new("room", "ada", "ada-tab-1");
        let second = AuthenticatedScope::new("room", "ada", "ada-tab-2");
        let other = AuthenticatedScope::new("room", "bea", "ada-tab-1");
        assert_ne!(
            first.partition(Scope::Session),
            other.partition(Scope::Session)
        );
        assert_eq!(first.partition(Scope::Space), other.partition(Scope::Space));
        assert_eq!(first.partition(Scope::User), second.partition(Scope::User));
        assert_ne!(first.partition(Scope::User), other.partition(Scope::User));
        assert_ne!(
            first.partition(Scope::Session),
            second.partition(Scope::Session)
        );
        let mut a = SessionRows::default();
        let mut b = SessionRows::default();
        assert!(a.put("draft".into(), "first draft"));
        assert_eq!(b.get("draft"), None);
        assert!(b.put("draft".into(), "second draft"));
        assert_eq!(a.get("draft"), Some(&"first draft"));
        assert_eq!(b.get("draft"), Some(&"second draft"));
        assert_eq!(a.revision(), 1);
        assert_eq!(b.revision(), 1);
    }
}
