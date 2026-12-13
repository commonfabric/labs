//! Space authorization (SPACE-9 through SPACE-15). Every use resolves the
//! principal against the live relation shared by the space's writer.

use std::{collections::HashSet, sync::Arc};

use commonfabric_core_ir::identity::Id;
pub use commonfabric_core_store::members::{Member, Role, Subject};
use commonfabric_core_store::{
    binding::{self, Store},
    events::PrincipalId,
    members::Members,
};

/// The inputs to a role check. Provisioned principals supply the policy for
/// a space whose durable membership has yet to be populated.
#[derive(Clone, Default)]
pub struct SpaceRoles {
    members: Members,
    writers: Arc<HashSet<PrincipalId>>,
    owner: Option<PrincipalId>,
    home: bool,
}

impl SpaceRoles {
    /// A space without any provisioned access.
    pub fn new(members: &Members) -> Self {
        Self::default().with_members(members)
    }

    /// Provisioned signers for an unpopulated space.
    pub fn provisioned(writers: impl IntoIterator<Item = PrincipalId>) -> Self {
        Self {
            writers: Arc::new(writers.into_iter().collect()),
            ..Self::default()
        }
    }

    /// Binds a provisioned policy to the live relation on open.
    pub fn with_members(mut self, members: &Members) -> Self {
        self.members = members.clone();
        self
    }

    pub fn with_owner(mut self, owner: PrincipalId) -> Self {
        self.owner = Some(owner);
        self
    }

    /// A personal space is private to the principal it names (SPACE-13).
    pub fn home(owner: PrincipalId) -> Self {
        Self {
            home: true,
            ..Self::default().with_owner(owner)
        }
    }

    /// Identities needed to provision signing and per-principal resources.
    pub fn principals(&self) -> Vec<PrincipalId> {
        self.writers.iter().copied().collect()
    }

    /// Supplies the initial root designation for a provisioned space.
    pub fn founder(&self) -> Option<PrincipalId> {
        self.owner
    }
}

/// Returns the greater of the principal and everyone entries in one read.
/// An absent principal in a populated space gets no configuration fallback.
pub fn role(principal: PrincipalId, space: &SpaceRoles) -> Option<Role> {
    if space.home && space.owner != Some(principal) {
        return None;
    }
    if let Some((own, everyone)) = space.members.entries(principal).ok()? {
        return own.max(everyone.map(|r| r.min(Role::Writer)));
    }
    if space.owner == Some(principal) {
        Some(Role::Owner)
    } else {
        space.writers.contains(&principal).then_some(Role::Writer)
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
    let space = SpaceRoles {
        owner: store.root_founder()?,
        ..SpaceRoles::new(store.members())
    };
    if role(actor, &space) != Some(Role::Owner) {
        return Ok(false);
    }
    store.write(|writer| writer.root_event(actor, event, target))
}
