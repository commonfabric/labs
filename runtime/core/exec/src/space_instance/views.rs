//! Admission and host-only projections for the membership views.

use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_store::schema::outcome::ReasonClass;

use super::{Member, Members, PrincipalId, ReviewSurface, Role, SpaceInstance, Subject};
use crate::roles::SpaceRoles;

/// Resolves the stronger of the two entries under one relation lock.
/// RULING-PENDING(SPACE-11). RULING-PENDING(SPACE-12).
/// RULING-PENDING(SPACE-14). RULING-PENDING(SPACE-15).
pub fn role(members: &Members, principal: PrincipalId, sender_role_enabled: bool) -> Option<Role> {
    crate::roles::role(principal, &SpaceRoles::new(members))
        .filter(|&r| r != Role::Sender || sender_role_enabled)
}

/// Message classes grouped by the minimum role in SPACE-10.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpaceMessageKind {
    Open,
    DescribeVerbs,
    SendEvent,
    ReadOwnOutcome,
    ReadNamedRow,
    Me,
    Subscribe,
    Read,
    Write,
    CreateInstance,
    Administer,
}

/// Checks message admission. Reads and writes still require label checks.
/// RULING-PENDING(SPACE-10).
pub fn admits_message(
    role: Option<Role>,
    kind: SpaceMessageKind,
    sender_role_enabled: bool,
) -> bool {
    use SpaceMessageKind::*;
    let Some(role) = role else { return false };
    if role == Role::Sender && !sender_role_enabled {
        return false;
    }
    match kind {
        Open | DescribeVerbs | SendEvent | ReadOwnOutcome | ReadNamedRow | Me => true,
        Subscribe | Read => role.can_read(),
        Write | CreateInstance => role.can_write(),
        Administer => role.is_owner(),
    }
}

/// Effective authority and whether the caller's entry supplies that role.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Me {
    pub role: Role,
    pub from_own_entry: bool,
    pub entry_id: Option<[u8; 16]>,
}

/// Public space metadata at the current generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Space {
    pub space_id: [u8; 32],
    pub root_lineage: Option<LineageId>,
    pub created_at_ms: i64,
    pub generation: u64,
    pub is_home: bool,
    pub deleted: bool,
}

/// Origin of a transition in the member relation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeCause {
    Projection,
    Genesis,
    Grant,
    Revoke,
    Leave,
    Redemption(super::InvitationId),
}

/// One SPACE-20 transition at a monotone membership position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MembershipChange {
    pub at: u64,
    pub by: Option<PrincipalId>,
    pub subject: Subject,
    pub before: Option<Role>,
    pub after: Option<Role>,
    pub cause: ChangeCause,
    pub evidence_digest: Option<[u8; 32]>,
    pub surface: Option<ReviewSurface>,
}

impl SpaceInstance {
    /// Returns the caller's own effective role, including sender.
    /// RULING-PENDING(SPACE-16).
    pub fn me(&self, actor: PrincipalId) -> Result<Me, ReasonClass> {
        let role = self.require_role(actor)?;
        let me = self
            .store
            .members()
            .me(actor)
            .ok_or(ReasonClass::NotFound)?;
        Ok(Me {
            role,
            from_own_entry: me.from_own_entry,
            entry_id: me.personal.map(|e| e.id),
        })
    }

    /// Returns the fixed lineage and creation metadata to readers.
    pub fn space(&self, actor: PrincipalId) -> Result<Space, ReasonClass> {
        if !self.require_role(actor)?.can_read() {
            return Err(ReasonClass::Policy);
        }
        Ok(self.metadata)
    }

    pub(super) fn owner(&self, actor: PrincipalId) -> Result<(), ReasonClass> {
        if !self.require_role(actor)?.is_owner() {
            return Err(ReasonClass::Policy);
        }
        Ok(())
    }

    /// Returns all live entries ordered by their most recent change.
    pub fn members(&self, actor: PrincipalId) -> Result<Vec<Member>, ReasonClass> {
        self.space(actor)?;
        Ok(self
            .store
            .members()
            .snapshot()
            .ok_or(ReasonClass::Unavailable)?
            .into_iter()
            .map(|e| e.member)
            .collect())
    }

    /// Returns the complete membership history in commit order.
    pub fn changes(&self, actor: PrincipalId) -> Result<&[MembershipChange], ReasonClass> {
        self.owner(actor)?;
        if self.changes.get().is_none() {
            let history = self
                .store
                .member_changes()
                .map_err(|_| ReasonClass::Unavailable)?;
            let _ = self
                .changes
                .set(history.into_iter().map(Into::into).collect());
        }
        Ok(self.changes.get().expect("membership history initialized"))
    }
}

impl SpaceInstance {
    /// Monotone position of the member relation within the authority log.
    pub fn membership_position(&self) -> u64 {
        self.position
    }

    /// Returns the new entry only when the space turn inserted a subject.
    pub fn inserted_member(&self, previous: u64) -> Option<crate::runtime::SpaceMember> {
        let change = self.last_change?;
        if change.at <= previous || change.before.is_some() {
            return None;
        }
        self.store.members().entry(change.subject).map(Into::into)
    }

    /// Supplies a membership snapshot solely for pre-admission queue selection.
    pub fn queue_roles(&self) -> impl Iterator<Item = (Subject, Role)> + '_ {
        self.store
            .members()
            .snapshot()
            .into_iter()
            .flatten()
            .map(|e| (e.member.subject, e.member.role))
    }
}
