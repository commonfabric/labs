//! Space authorization (SPACE-9 through SPACE-15). Every use resolves the
//! principal against the live relation shared by the space's writer.

use commonfabric_core_ir::identity::Id;
pub use commonfabric_core_store::members::{Member, Role, Subject};
use commonfabric_core_store::{
    binding::{self, Store},
    events::PrincipalId,
    members::Members,
};

/// Whose requests count together. A space and a listed person can have
/// identical identifier bytes and still have separate limits.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Payer {
    Person(PrincipalId),
    Visitors([u8; 32]),
}

impl Payer {
    /// The identifier recorded with a request. Accounting uses the full key.
    pub(crate) fn id(self) -> [u8; 32] {
        match self {
            Self::Person(person) => person.0,
            Self::Visitors(space) => space,
        }
    }
}

/// A live view of the durable member relation.
#[derive(Clone, Default)]
pub struct SpaceRoles(Members);

impl SpaceRoles {
    pub fn with_members(self, members: &Members) -> Self {
        Self::new(members)
    }

    /// Collects the participant projection for a reader of this space.
    pub fn participants(&self, actor: PrincipalId) -> Option<Vec<crate::runtime::SpaceMember>> {
        if !role(actor, self)?.can_read() {
            return None;
        }
        Some(self.0.snapshot()?.into_iter().map(Into::into).collect())
    }

    pub fn new(members: &Members) -> Self {
        Self(members.clone())
    }

    /// A new key costs nothing, so everybody without an entry of their own
    /// shares one limit in this space.
    pub fn payer(&self, space: [u8; 32], person: PrincipalId) -> Payer {
        if self.0.get(Subject::Principal(person)).is_some() {
            Payer::Person(person)
        } else {
            Payer::Visitors(space)
        }
    }
}

/// Resolves both entries under the same read lock. An empty or fenced
/// relation grants no role.
pub fn role(principal: PrincipalId, space: &SpaceRoles) -> Option<Role> {
    let (own, everyone) = space.0.entries(principal).ok()??;
    own.max(everyone.map(|r| r.min(Role::Writer)))
}

/// Answers who has which role in a space, from the live relation or from a snapshot.
pub trait SpaceMembers {
    /// The role of a principal, also through the entry for everyone.
    fn role_of(&self, principal: PrincipalId) -> Option<Role>;

    /// Whether every principal may read the space. A fenced relation admits none.
    fn everyone_reads(&self) -> bool;
}

impl SpaceMembers for SpaceRoles {
    fn role_of(&self, principal: PrincipalId) -> Option<Role> {
        role(principal, self)
    }

    fn everyone_reads(&self) -> bool {
        matches!(
            self.0.entries(PrincipalId([0; 32])),
            Ok(Some((_, Some(role)))) if role.can_read()
        )
    }
}

/// Checks the actor before both a new designation and a retry. The exclusive
/// writer keeps the relation stable through the root transaction.
pub fn designate_root(
    store: &mut Store,
    actor: PrincipalId,
    event: &[u8],
    target: Option<Id>,
) -> binding::Result<bool> {
    let space = SpaceRoles::new(store.members());
    if role(actor, &space) != Some(Role::Owner) {
        return Ok(false);
    }
    store.write(|writer| writer.root_event(actor, event, target))
}
