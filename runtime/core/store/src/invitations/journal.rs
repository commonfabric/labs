//! Digest-only invitation events share the membership sequence in SQLite.

use serde::{Deserialize, Serialize};

use crate::{binding::Database, members::Subject};

use super::{InvitationId, InvitationRole, PrincipalId, Result, Role, SpaceId};

type MemberUpdate = (Subject, Option<Role>);

type Names = (Option<String>, Option<String>);

fn unnamed(names: &Names) -> bool {
    names.0.is_none() && names.1.is_none()
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Event {
    Issue {
        space: SpaceId,
        id: InvitationId,
        role: InvitationRole,
        addressee: Option<[u8; 32]>,
        secret_digest: Option<[u8; 32]>,
        max_uses: u32,
        expires_at_ms: i64,
        note: String,
        issuer: [u8; 32],
        // MessagePack fields are positional. Omit the pair together so replay
        // reproduces the original bytes even for a record with no names.
        #[serde(default, skip_serializing_if = "unnamed")]
        names: Names,
    },
    Withdraw {
        id: InvitationId,
    },
    OwnerLoss {
        issuer: [u8; 32],
        role: Option<u8>,
    },
    Redeem {
        id: InvitationId,
        principal: [u8; 32],
        before: Option<u8>,
        role: u8,
        root: Option<[u8; 32]>,
        now_ms: i64,
    },
}

impl Event {
    pub(crate) fn member(&self) -> Result<Option<MemberUpdate>> {
        let (id, role) = match self {
            Self::Redeem {
                principal, role, ..
            } => (*principal, Some(*role)),
            Self::OwnerLoss { issuer, role } => (*issuer, *role),
            _ => return Ok(None),
        };
        Ok(Some((
            Subject::Principal(PrincipalId(id)),
            role.map(Role::decode).transpose()?,
        )))
    }
}

impl Event {
    /// Losing ownership withdraws every unspent invitation by that issuer.
    pub(crate) fn owner_loss(
        db: &Database,
        subject: Subject,
        role: Option<Role>,
    ) -> Result<Option<Self>> {
        if let Subject::Principal(issuer) = subject
            && !db
                .query(
                    "SELECT 1 FROM invitations WHERE issuer=? AND withdrawn_at_position IS NULL
                 AND uses_spent<max_uses LIMIT 1",
                    [issuer.0],
                    |_| Ok(()),
                )?
                .is_empty()
        {
            return Ok(Some(Self::OwnerLoss {
                issuer: issuer.0,
                role: role.map(|r| r as u8),
            }));
        }
        Ok(None)
    }
}
