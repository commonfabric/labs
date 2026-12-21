//! Space authorization (SPACE-9 through SPACE-15). Every use resolves the
//! principal against the live relation shared by the space's writer.

use commonfabric_core_ir::identity::Id;
pub use commonfabric_core_store::members::{Member, Role, Subject};
use commonfabric_core_store::{
    binding::{self, Store},
    events::PrincipalId,
    members::Members,
};

/// Resolves the stronger of the two entries under one relation lock.
/// RULING-PENDING(SPACE-11). RULING-PENDING(SPACE-12).
/// RULING-PENDING(SPACE-14). RULING-PENDING(SPACE-15).
pub fn member_role(
    members: &Members,
    principal: PrincipalId,
    sender_role_enabled: bool,
) -> Option<Role> {
    crate::roles::role(principal, &SpaceRoles::new(members))
        .filter(|&r| r != Role::Sender || sender_role_enabled)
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
}

/// Resolves both entries under the same read lock. An empty or fenced
/// relation grants no role.
pub fn role(principal: PrincipalId, space: &SpaceRoles) -> Option<Role> {
    let (own, everyone) = space.0.entries(principal).ok()??;
    own.max(everyone.map(|r| r.min(Role::Writer)))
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
