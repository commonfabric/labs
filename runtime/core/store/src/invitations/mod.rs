//! Owner-issued invitations and principal-bound redemption receipts.
//! The host authenticates the actor, verifies the reviewed surface, and
//! supplies deployment settings and the event clock.

#![forbid(unsafe_code)]

pub(crate) mod journal;
mod records;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, digest::CtOutput};

use crate::{
    binding::{Error, Result, Store},
    events::PrincipalId,
    members::{Role, Subject},
    two_commit::SpaceId,
};

use journal::Event;
use records::Invitation;

/// Random identifier supplied by the issuing client.
pub type InvitationId = [u8; 16];

/// Roles an invitation can confer, independent of the redeemer's own role.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum InvitationRole {
    Reader,
    Writer,
}

impl TryFrom<Role> for InvitationRole {
    type Error = Error;

    fn try_from(role: Role) -> Result<Self> {
        match role {
            Role::Reader => Ok(Self::Reader),
            Role::Writer => Ok(Self::Writer),
            Role::Sender | Role::Owner => Err(Error::Format("Invalid invitation role")),
        }
    }
}

impl From<InvitationRole> for Role {
    fn from(role: InvitationRole) -> Self {
        match role {
            InvitationRole::Reader => Role::Reader,
            InvitationRole::Writer => Role::Writer,
        }
    }
}

/// Deployment bounds. Open invitations require explicit opt-in.
#[derive(Clone, Copy, Default)]
pub struct Settings {
    pub invitation_by_secret: bool,
    pub max_lifetime_ms: i64,
}

/// Terms shown by the trusted surface, including the effect on read access.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Review {
    pub role: Role,
    pub addressee: Option<PrincipalId>,
    pub max_uses: u32,
    pub expires_at_ms: i64,
    pub shows_member_access: bool,
}

/// Request metadata. The secret is a separate, borrowed argument.
#[derive(Clone)]
pub struct Issue {
    pub issuer: PrincipalId,
    pub acts_for: bool,
    pub id: InvitationId,
    pub role: Role,
    pub addressee: Option<PrincipalId>,
    pub max_uses: u32,
    pub expires_at_ms: i64,
    pub note: String,
    pub reviewed: Option<Review>,
}

/// The authenticated identity of a preview request.
#[derive(Clone, Copy)]
pub struct Actor {
    pub principal: PrincipalId,
    pub acts_for: bool,
}

/// State as of the owner's read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Active,
    Expired,
    Spent,
    Withdrawn,
}

/// Owner projection of one invitation (SHARE-12).
#[derive(Debug, Eq, PartialEq)]
pub struct InvitationSummary {
    pub id: InvitationId,
    pub state: State,
    pub remaining_uses: u32,
    pub role: Role,
    pub addressee: Option<PrincipalId>,
    pub note: String,
    pub expires_at_ms: i64,
    pub issuer: PrincipalId,
    pub created_at_position: u64,
    pub withdrawn_at_position: Option<u64>,
}

/// The only fields released before joining.
#[derive(Debug, Eq, PartialEq)]
pub struct InvitationPreview {
    pub note: String,
    pub role: Role,
    pub expires_at_ms: i64,
    pub issuer: PrincipalId,
    pub root_lineage: Option<[u8; 32]>,
}

/// A receipt at the position of the corresponding membership change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Redemption {
    pub invitation_id: InvitationId,
    pub principal: PrincipalId,
    pub role_granted: Role,
    pub position: u64,
    pub redeemed_at_ms: i64,
}

/// Cause attached to a membership change made by this module.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeCause {
    Redemption(InvitationId),
}

/// The actor and subject of a redemption are the same principal.
#[derive(Debug, Eq, PartialEq)]
pub struct MembershipChange {
    pub principal: PrincipalId,
    pub position: u64,
    pub before: Option<Role>,
    pub after: Role,
    pub cause: ChangeCause,
}

/// Original result, including the designated instance for address assembly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Redeemed {
    pub role: Role,
    pub root: Option<[u8; 32]>,
}

/// Every refused request maps to the missing-space response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RedeemFailure {
    UniformNotFound,
}

fn digest(space: SpaceId, id: InvitationId, secret: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"commonfabric/invitation/secret\0")
        .chain_update(space)
        .chain_update(id)
        .chain_update(secret)
        .finalize()
        .into()
}

fn matches_digest(expected: &[u8; 32], presented: [u8; 32]) -> bool {
    CtOutput::<Sha256>::new((*expected).into()) == CtOutput::new(presented.into())
}

fn owner(store: &Store, actor: PrincipalId) -> Result<()> {
    if store
        .members()
        .get(Subject::Principal(actor))
        .is_some_and(|m| m.role.is_owner())
    {
        Ok(())
    } else {
        Err(Error::Format("Owner required"))
    }
}

/// Issues reviewed terms. Only the digest crosses the transaction boundary.
pub fn issue_invitation(
    store: &mut Store,
    space_id: SpaceId,
    (params, secret): (Issue, Option<&[u8]>),
    settings: Settings,
    now_ms: i64,
) -> Result<()> {
    owner(store, params.issuer)?;
    // RULING-PENDING(SHARE-3)
    let role = InvitationRole::try_from(params.role)?;
    let reviewed = Review {
        role: params.role,
        addressee: params.addressee,
        max_uses: params.max_uses,
        expires_at_ms: params.expires_at_ms,
        shows_member_access: true,
    };
    if params.acts_for
        || params.reviewed != Some(reviewed)
        || params.max_uses == 0
        || params.note.chars().count() > 500
        || params.expires_at_ms <= now_ms
        || params.expires_at_ms > now_ms.saturating_add(settings.max_lifetime_ms)
    {
        return Err(Error::Format("Invalid invitation"));
    }
    // RULING-PENDING(SHARE-4)
    let secret_digest = match (params.addressee, secret) {
        (Some(_), None) if params.max_uses == 1 => None,
        (None, Some(bytes)) if settings.invitation_by_secret && bytes.len() >= 16 => {
            // Notes are public to every holder of the invitation.
            if params
                .note
                .as_bytes()
                .windows(bytes.len())
                .any(|part| part == bytes)
            {
                return Err(Error::Format("Invalid invitation note"));
            }
            Some(digest(space_id, params.id, bytes))
        }
        _ => return Err(Error::Format("Invalid invitation terms")),
    };
    let event = Event::Issue {
        space: space_id,
        id: params.id,
        role,
        addressee: params.addressee.map(|p| p.0),
        secret_digest,
        max_uses: params.max_uses,
        expires_at_ms: params.expires_at_ms,
        note: params.note,
        issuer: params.issuer.0,
    };
    journal::prepare_issue(store)?;
    store.commit_invitation(|db| {
        if !records::exists(&db.read_only(), "invitations")? {
            records::prepare(db)?;
        }
        if !db
            .query(
                "SELECT 1 WHERE EXISTS(SELECT 1 FROM invitations WHERE id=?)
                 OR (SELECT space FROM invitations LIMIT 1)<>?",
                params![params.id, space_id],
                |_| Ok(()),
            )?
            .is_empty()
        {
            return Err(Error::Format("Duplicate invitation or wrong space"));
        }
        Ok(((), Some(event)))
    })
}

/// Withdraws an invitation on any current owner's request.
pub fn withdraw_invitation(store: &mut Store, actor: PrincipalId, id: InvitationId) -> Result<()> {
    owner(store, actor)?;
    store.commit_invitation(|db| {
        let invitation = Invitation::load(&db.read_only(), id)?;
        Ok((
            (),
            (!invitation.withdrawn()).then_some(Event::Withdraw { id }),
        ))
    })
}

/// Reads a live invitation without consuming a use or recording a receipt.
pub fn preview_invitation(
    store: &Store,
    space_id: SpaceId,
    actor: Actor,
    id: InvitationId,
    secret: Option<&[u8]>,
    root_lineage: Option<[u8; 32]>,
    now_ms: i64,
) -> Option<InvitationPreview> {
    // RULING-PENDING(SHARE-11)
    if actor.acts_for || store.members().entries(actor.principal).is_err() {
        return None;
    }
    let invitation = Invitation::load(&store.db(), id).ok()?;
    if !invitation.admits(space_id, actor.principal, secret)
        || invitation.state(now_ms) != State::Active
    {
        return None;
    }
    Some(InvitationPreview {
        note: invitation.note,
        role: invitation.role,
        expires_at_ms: invitation.expires_at_ms,
        issuer: invitation.issuer,
        root_lineage,
    })
}

/// Redeems once for the authenticated principal. A retry verifies the same
/// credentials and returns the stored result even after revocation.
pub fn redeem_invitation(
    store: &mut Store,
    space_id: SpaceId,
    actor: PrincipalId,
    acts_for: bool,
    id: InvitationId,
    secret: Option<&[u8]>,
    now_ms: i64,
) -> std::result::Result<Redeemed, RedeemFailure> {
    // RULING-PENDING(SHARE-9)
    if acts_for || store.members().entries(actor).ok().flatten().is_none() {
        return Err(RedeemFailure::UniformNotFound);
    }
    store
        .commit_invitation(|db| {
            let prior = records::outcome(db, id, actor)?;
            let invitation = Invitation::load(&db.read_only(), id)?;
            if !invitation.admits(space_id, actor, secret) {
                return Err(Error::Format("Invitation refused"));
            }
            if let Some(outcome) = prior {
                return Ok((outcome, None));
            }
            if invitation.state(now_ms) != State::Active {
                return Err(Error::Format("Invitation refused"));
            }
            let before = records::own_role(db, actor)?;
            let role = before.unwrap_or(invitation.role).max(invitation.role);
            let root = records::root(db)?;
            let event = Event::Redeem {
                id,
                principal: actor.0,
                before: before.map(|r| r as u8),
                role: role as u8,
                root,
                now_ms,
            };
            Ok((Redeemed { role, root }, Some(event)))
        })
        .map_err(|_| RedeemFailure::UniformNotFound)
}

/// Lists invitations in issuance order for a current owner.
pub fn invitations(
    store: &Store,
    actor: PrincipalId,
    now_ms: i64,
) -> Result<Vec<InvitationSummary>> {
    owner(store, actor)?;
    records::summaries(store, now_ms)
}

/// Lists one receipt per invitation and principal for a current owner.
pub fn redemptions(store: &Store, actor: PrincipalId) -> Result<Vec<Redemption>> {
    owner(store, actor)?;
    records::receipts(store)
}

/// Reads the membership change for a redemption at its shared position.
pub fn membership_change(
    store: &Store,
    actor: PrincipalId,
    position: u64,
) -> Result<Option<MembershipChange>> {
    owner(store, actor)?;
    records::change(store, position)
}
