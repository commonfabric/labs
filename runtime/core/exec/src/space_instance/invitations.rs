//! Reviewed invitation terms and single-transaction redemption.

use super::{
    PrincipalId, ReviewError, ReviewEvidence, Role, Session, SpaceInstance, SpaceVerb, SpaceVerbId,
    not_found, projection, transaction::Invocation,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::SessionCrypto;
use commonfabric_core_store::{
    binding::{self, Error},
    events::EventTarget,
    invitations::{self as store, Issue, PresentedDigest},
    schema::{
        Value,
        outcome::{Disposition, Outcome, Reason, ReasonClass, Shown},
    },
};

pub use store::{
    InvitationId, InvitationPreview, InvitationSummary, Redemption, Settings as InvitationSettings,
    State as InvitationState,
};

/// Client terms of an invitation. The authenticated session supplies the issuer.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Invite<'a> {
    pub id: InvitationId,
    pub role: Role,
    pub addressee: Option<PrincipalId>,
    pub max_uses: u32,
    pub expires_at_ms: i64,
    pub note: &'a str,
    pub secret: Option<&'a [u8]>,
}

impl Invite<'_> {
    /// Binds the member-access warning and all terms to the SPACE-25 gesture.
    /// The enclosing signature binds the space and verb.
    pub fn args_digest(self) -> [u8; 32] {
        content_hash(&self.review_bytes())
    }

    pub(super) fn review_bytes(self) -> Vec<u8> {
        let mut bytes = b"cf-invite/member-access\0".to_vec();
        bytes.extend(self.id);
        bytes.push(self.role as u8);
        bytes.push(u8::from(self.addressee.is_some()));
        if let Some(actor) = self.addressee {
            bytes.extend(actor.0);
        }
        bytes.extend(self.max_uses.to_le_bytes());
        bytes.extend(self.expires_at_ms.to_le_bytes());
        bytes.extend((self.note.len() as u64).to_le_bytes());
        bytes.extend(self.note.as_bytes());
        if let Some(secret) = self.secret {
            bytes.extend(content_hash(secret));
        }
        bytes
    }
}

/// The original result of the principal's first redemption.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Redeemed {
    pub role: Role,
    pub root_instance: Option<[u8; 32]>,
}

/// A wire secret converted to a store proof and a lookup key at ingress.
#[derive(Clone, Copy)]
pub struct Presentation {
    proof: PresentedDigest,
    digest: [u8; 32],
}

impl Presentation {
    /// The space- and invitation-bound representation retained in batch history.
    pub fn digest(self) -> [u8; 32] {
        self.digest
    }

    pub fn new(space: [u8; 32], id: InvitationId, secret: &[u8]) -> Option<Self> {
        Some(Self {
            proof: PresentedDigest::new(space, id, secret)?,
            digest: store::digest(space, id, secret),
        })
    }
}

fn reviewed(outcome: Outcome) -> Result<(), ReviewError> {
    match outcome.disposition {
        Disposition::Committed { .. } => Ok(()),
        Disposition::Refused { reason } => Err(ReviewError::Refused(reason)),
        _ => Err(ReviewError::Refused(Reason::new(ReasonClass::Unavailable))),
    }
}

impl SpaceInstance {
    /// Sets the deployment's lifetime bound and explicit open-invitation opt-in
    /// for this writer. The default admits no new issuance.
    pub fn set_invitation_settings(&mut self, settings: InvitationSettings) {
        self.settings = settings;
    }

    /// Previews redeemable terms without recording a read or requiring membership.
    pub fn invitation(
        &self,
        session: Session,
        id: InvitationId,
        secret: Option<&[u8]>,
        now_ms: i64,
    ) -> Option<InvitationPreview> {
        if self.fenced || self.deleted() || self.metadata.is_home {
            return None;
        }

        let presented = match secret {
            Some(bytes) => Some(Presentation::new(self.space_id(), id, bytes)?),
            None => None,
        };
        self.preview(session, id, presented, now_ms)
    }

    /// Returns only the public preview of active terms proved at ingress.
    pub fn preview(
        &self,
        session: Session,
        id: InvitationId,
        presented: Option<Presentation>,
        now_ms: i64,
    ) -> Option<InvitationPreview> {
        if self.deleted() || self.metadata.is_home || session.acts_for {
            return None;
        }
        let lineage = self.metadata.root_lineage.map(|l| l.0);
        let Some(p) = presented else {
            return store::preview_invitation(
                &self.store,
                self.space_id(),
                store::Actor {
                    principal: session.principal,
                    acts_for: false,
                },
                id,
                None,
                lineage,
                now_ms,
            );
        };
        if !self.settings.invitation_by_secret || !self.matches(id, p).ok()? {
            return None;
        }
        let t = self
            .invitations(self.owners().next()?, now_ms)
            .ok()?
            .into_iter()
            .find(|t| t.id == id && t.addressee.is_none() && t.state == InvitationState::Active)?;
        Some(InvitationPreview {
            note: t.note,
            role: t.role,
            issuer: t.issuer,
            expires_at_ms: t.expires_at_ms,
            root_lineage: lineage,
        })
    }

    fn matches(&self, id: InvitationId, p: Presentation) -> binding::Result<bool> {
        Ok(projection::get(
            &self.store,
            projection::INVITATIONS,
            content_hash(&p.digest),
        )?
        .is_some_and(|e| e.fields.get(&1) == Some(&Value::Bytes(id.to_vec()))))
    }

    /// Returns the digest-free owner projection in issuance order.
    pub fn invitations(
        &self,
        actor: PrincipalId,
        now_ms: i64,
    ) -> Result<Vec<InvitationSummary>, ReasonClass> {
        self.invitation_owner(actor)?;
        store::invitations(&self.store, actor, now_ms).map_err(|_| ReasonClass::Unavailable)
    }

    /// Returns the owner's redemption history in membership order.
    pub fn redemptions(&self, actor: PrincipalId) -> Result<Vec<Redemption>, ReasonClass> {
        self.invitation_owner(actor)?;
        store::redemptions(&self.store, actor).map_err(|_| ReasonClass::Unavailable)
    }

    fn invitation_owner(&self, actor: PrincipalId) -> Result<(), ReasonClass> {
        if self.role(actor) == Some(Role::Owner) {
            Ok(())
        } else {
            Err(ReasonClass::NotFound)
        }
    }

    /// Issues the reviewed terms once for this owner and event.
    pub fn invite(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        event: &[u8],
        args: Invite<'_>,
        evidence: Option<&ReviewEvidence>,
        now_ms: i64,
    ) -> Result<(), ReviewError> {
        reviewed(self.invoke(
            crypto,
            session,
            event,
            SpaceVerb::Invite(args),
            evidence,
            now_ms,
        )?)
    }

    pub(super) fn issue(
        &mut self,
        call: &Invocation,
        actor: PrincipalId,
        args: Invite<'_>,
        review: Option<commonfabric_core_store::space::VerifiedReview>,
    ) -> binding::Result<Outcome> {
        if self.metadata.is_home
            || args.secret.is_some_and(|s| {
                s.len() < 16 || args.note.as_bytes().windows(s.len()).any(|w| w == s)
            })
        {
            return call.submit(
                &mut self.store,
                None,
                Some(ReasonClass::Guard),
                |_| unreachable!(),
            );
        }
        let issue = Issue {
            issuer: actor,
            acts_for: false,
            id: args.id,
            role: args.role,
            addressee: args.addressee,
            max_uses: args.max_uses,
            expires_at_ms: args.expires_at_ms,
            note: args.note.to_owned(),
            reviewed: Some(store::Review {
                role: args.role,
                addressee: args.addressee,
                max_uses: args.max_uses,
                expires_at_ms: args.expires_at_ms,
                shows_member_access: true,
            }),
        };

        let digest = args
            .secret
            .map(|s| store::digest(self.space_id(), args.id, s));
        let mut index = projection::load(&self.store, projection::INVITATIONS)?;
        let result = call.submit(&mut self.store, review, None, |tx| {
            tx.invite(issue, digest, self.settings)?;
            if let Some(d) = digest {
                let key = content_hash(&d);
                index.insert(
                    key,
                    projection::row(key, tx.positions.batch, Value::Bytes(args.id.to_vec())),
                );
                projection::publish(tx.writer, projection::INVITATIONS, index)?;
            }
            Ok(Value::Unit)
        });
        match result {
            Err(Error::Format(_)) => call.submit(
                &mut self.store,
                None,
                Some(ReasonClass::Guard),
                |_| unreachable!(),
            ),
            r => r,
        }
    }

    pub fn withdraw(
        &mut self,
        session: Session,
        event: &[u8],
        id: InvitationId,
    ) -> Result<(), ReviewError> {
        self.invitation_owner(session.principal)
            .map_err(|c| ReviewError::Refused(Reason::new(c)))?;
        if session.acts_for {
            return Err(ReviewError::Refused(Reason::new(ReasonClass::Evidence)));
        }
        let call = self.invocation(
            session.principal,
            SpaceVerbId::Withdraw,
            Some(event),
            content_hash(&id),
            0,
        )?;
        reviewed(call.submit(&mut self.store, None, None, |tx| {
            tx.withdraw(id)?;
            Ok(Value::Unit)
        })?)
    }

    /// RULING-PENDING(SHARE-9)
    pub fn redeem(
        &mut self,
        session: Session,
        event: &[u8],
        id: InvitationId,
        secret: Option<&[u8]>,
        now_ms: i64,
    ) -> Result<Redeemed, ReasonClass> {
        let miss = ReasonClass::NotFound;
        let presented = match secret {
            Some(bytes) => Some(Presentation::new(self.space_id(), id, bytes).ok_or(miss)?),
            None => None,
        };
        let out = self
            .redeem_digest(
                session,
                event,
                id,
                presented,
                SpaceVerb::Redeem(id, secret).args_digest(),
                now_ms,
            )
            .map_err(|_| miss)?;
        let Disposition::Committed {
            result: Shown::Value(Value::Record(fields)),
            ..
        } = out.disposition
        else {
            return Err(miss);
        };
        let role = match fields.get(&1) {
            Some(Value::Enum(1)) => Role::Reader,
            Some(Value::Enum(2)) => Role::Writer,
            Some(Value::Enum(3)) => Role::Owner,
            _ => return Err(miss),
        };
        Ok(Redeemed {
            role,
            root_instance: match fields.get(&2) {
                Some(Value::Ref(id)) => Some(*id),
                _ => None,
            },
        })
    }

    /// Checks the deployment setting on every presentation, including retries.
    pub fn redeem_digest(
        &mut self,
        session: Session,
        event: &[u8],
        id: InvitationId,
        presented: Option<Presentation>,
        digest: [u8; 32],
        now_ms: i64,
    ) -> binding::Result<Outcome> {
        let actor = session.principal;
        if self.deleted()
            || self.metadata.is_home
            || session.acts_for
            || !(16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&event.len())
            || (presented.is_some() && !self.settings.invitation_by_secret)
        {
            return Ok(not_found(event));
        }
        let instance = self.call.as_ref().map_or_else(
            || content_hash(super::SPACE_INSTANCE.as_bytes()),
            |c| c.instance,
        );
        let target = EventTarget {
            instance,
            handler: 8,
            owning_row: None,
        };
        let mut index = projection::load(&self.store, projection::REDEMPTIONS)?;
        let retry = content_hash(&[actor.0.as_slice(), event].concat());
        if let Some(previous) = self.store.space_receipt(actor, target, event)? {
            if !index
                .get(&retry)
                .is_some_and(|e| e.fields.get(&1) == Some(&Value::Bytes(id.to_vec())))
            {
                return Ok(not_found(event));
            }
            let valid = match presented {
                Some(p) => self.matches(id, p)?,
                None => self.owners().next().is_some_and(|owner| {
                    self.invitations(owner, now_ms).is_ok_and(|terms| {
                        terms
                            .iter()
                            .any(|t| t.id == id && t.addressee == Some(actor))
                    })
                }),
            };
            return Ok(if valid { previous } else { not_found(event) });
        }
        let call = self.invocation(actor, SpaceVerbId::Redeem, Some(event), digest, now_ms)?;
        let result = call.submit(&mut self.store, None, None, |tx| {
            let joined = tx.redeem(id, presented.map(|p| p.proof))?;
            index.insert(
                retry,
                projection::row(retry, tx.positions.batch, Value::Bytes(id.to_vec())),
            );
            projection::publish(tx.writer, projection::REDEMPTIONS, index)?;
            let mut fields =
                std::collections::BTreeMap::from([(1, Value::Enum(joined.role as u32))]);
            if let Some(root) = joined.root {
                fields.insert(2, Value::Ref(root));
            }
            Ok(Value::Record(fields))
        });
        match result {
            Err(Error::Format(_)) => Ok(not_found(event)),
            Ok(r) => {
                self.refresh_members()?;
                Ok(r)
            }
            err => err,
        }
    }
}
