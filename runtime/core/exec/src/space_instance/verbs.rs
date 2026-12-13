//! SPACE-17 through SPACE-23. Each call holds the writer from the current
//! role check through publication of the settled outcome.

use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::SessionCrypto;
use commonfabric_core_store::{
    binding,
    schema::{
        Value,
        outcome::{Disposition, Outcome, Reason, ReasonClass},
    },
};

use super::{
    ChangeCause, InvitationId, Invite, MembershipChange, ReviewEvidence, Role, Session,
    SpaceInstance, SpaceVerbId, Subject, VerifiedReview,
};

/// Complete arguments of a reserved verb. Secrets live only for this call.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SpaceVerb<'a> {
    Grant(Subject, Role),
    Revoke(Subject),
    Leave,
    Delete([u8; 32]),
    Invite(Invite<'a>),
    Withdraw(InvitationId),
    Redeem(InvitationId, Option<&'a [u8]>),
}

impl std::fmt::Debug for SpaceVerb<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.id().fmt(f)
    }
}

impl SpaceVerb<'_> {
    /// Returns the handler used for retry and review binding.
    pub fn id(self) -> SpaceVerbId {
        match self {
            Self::Grant(..) => SpaceVerbId::Grant,
            Self::Revoke(_) => SpaceVerbId::Revoke,
            Self::Leave => SpaceVerbId::Leave,
            Self::Delete(_) => SpaceVerbId::Delete,
            Self::Invite(_) => SpaceVerbId::Invite,
            Self::Withdraw(_) => SpaceVerbId::Withdraw,
            Self::Redeem(..) => SpaceVerbId::Redeem,
        }
    }

    /// Encodes review arguments in field order. Invitation secrets are
    /// represented only by their digest.
    pub fn arguments(self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let key: &[u8] = match &self {
            Self::Invite(args) => return args.review_bytes(),
            Self::Withdraw(id) => return id.to_vec(),
            Self::Redeem(id, secret) => {
                bytes.extend(id);
                if let Some(secret) = secret {
                    bytes.extend(content_hash(secret));
                }
                return bytes;
            }
            Self::Leave => return 0u32.to_le_bytes().to_vec(),
            Self::Delete(id) => id,
            Self::Grant(subject, _) | Self::Revoke(subject) => match subject {
                Subject::Principal(id) => &id.0,
                Subject::Everyone => &[],
            },
        };
        let fields = if matches!(self, Self::Grant(..)) {
            2u32
        } else {
            1
        };
        bytes.extend(fields.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.push(5); // ABI bytes.
        bytes.extend((key.len() as u32).to_le_bytes());
        bytes.extend_from_slice(key);
        if let Self::Grant(_, role) = self {
            bytes.extend(2u32.to_le_bytes());
            bytes.push(7); // ABI enum.
            bytes.extend((role as u32).to_le_bytes());
        }
        bytes
    }

    /// Computes SHA-256 over the actual arguments being invoked.
    pub fn args_digest(self) -> [u8; 32] {
        content_hash(&self.arguments())
    }
}

impl SpaceInstance {
    /// Settles one event. The directory handles missing targets with
    /// `not_found` to keep the response independent of space existence.
    pub fn invoke(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        client_event_id: &[u8],
        verb: SpaceVerb,
        evidence: Option<&ReviewEvidence>,
        now_ms: i64,
    ) -> binding::Result<Outcome> {
        use commonfabric_core_store::{events::EventTarget, space::AdminChange};
        let actor = session.principal;
        let id = verb.id();
        if let SpaceVerb::Redeem(i, secret) = verb {
            let presented = secret.and_then(|s| super::Presentation::new(self.space_id(), i, s));
            if secret.is_some() && presented.is_none() {
                return Ok(not_found(client_event_id));
            }
            return self.redeem_digest(
                session,
                client_event_id,
                i,
                presented,
                verb.args_digest(),
                now_ms,
            );
        }
        let Some(role) = self.role(actor) else {
            return Ok(not_found(client_event_id));
        };
        if !(16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&client_event_id.len()) {
            let mut out = not_found(client_event_id);
            out.disposition = Disposition::Refused {
                reason: Reason::new(ReasonClass::Invalid),
            };
            return Ok(out);
        }
        if session.acts_for {
            let mut out = not_found(client_event_id);
            out.disposition = Disposition::Refused {
                reason: Reason::new(ReasonClass::Evidence),
            };
            return Ok(out);
        }
        if matches!(verb, SpaceVerb::Invite(_) | SpaceVerb::Withdraw(_)) && !role.is_owner() {
            return Ok(not_found(client_event_id));
        }
        let instance = self.call.as_ref().map_or_else(
            || content_hash(super::SPACE_INSTANCE.as_bytes()),
            |c| c.instance,
        );
        let target = EventTarget {
            instance,
            handler: id as u32,
            owning_row: None,
        };
        if let Some(previous) = self.store.space_receipt(actor, target, client_event_id)? {
            return Ok(previous);
        }
        let digest = verb.args_digest();
        let call = self.invocation(actor, id, Some(client_event_id), digest, now_ms)?;
        let decision = if verb == SpaceVerb::Leave {
            self.check(session, verb, None).map(|_| None)
        } else if !role.is_owner() {
            Err(Reason::new(ReasonClass::Policy))
        } else if matches!(verb, SpaceVerb::Withdraw(_)) {
            Ok(None)
        } else {
            self.verify(crypto, session, id, digest, evidence, now_ms)
                .and_then(|proof| {
                    if !matches!(verb, SpaceVerb::Invite(_)) {
                        self.check(session, verb, Some(proof))?;
                    }
                    Ok(Some(proof.into()))
                })
        };
        let review = match decision {
            Ok(r) => r,
            Err(reason) => {
                return call.submit(
                    &mut self.store,
                    None,
                    Some(reason.class()),
                    |_| unreachable!(),
                );
            }
        };
        if let SpaceVerb::Invite(args) = verb {
            return self.issue(&call, actor, args, review);
        }
        let result = call.submit(&mut self.store, review, None, |tx| {
            match verb {
                SpaceVerb::Grant(s, r) => tx.set_member(s, Some(r))?,
                SpaceVerb::Revoke(s) => tx.set_member(s, None)?,
                SpaceVerb::Leave => tx.leave()?,
                SpaceVerb::Delete(_) => tx.record_admin(AdminChange::Delete)?,
                SpaceVerb::Withdraw(i) => tx.withdraw(i)?,
                _ => unreachable!(),
            }
            Ok(Value::Unit)
        });
        match result {
            Err(binding::Error::Format(_)) if id == SpaceVerbId::Withdraw => call.submit(
                &mut self.store,
                None,
                Some(ReasonClass::Guard),
                |_| unreachable!(),
            ),
            Ok(outcome) => {
                self.refresh_members()?;
                self.metadata.deleted = id == SpaceVerbId::Delete;
                Ok(outcome)
            }
            err => err,
        }
    }

    pub(super) fn owners(&self) -> impl Iterator<Item = super::PrincipalId> + '_ {
        self.subjects.iter().filter_map(|&subject| match subject {
            Subject::Principal(id) if self.role(id) == Some(Role::Owner) => Some(id),
            _ => None,
        })
    }

    fn other_owner(&self, subject: Subject) -> bool {
        self.owners().any(|id| Subject::Principal(id) != subject)
    }

    // RULING-PENDING(SPACE-13). No transition may remove the final owner
    // or give a second principal read access to a personal space.
    fn check(
        &self,
        session: Session,
        verb: SpaceVerb,
        proof: Option<VerifiedReview>,
    ) -> Result<(Option<VerifiedReview>, Option<MembershipChange>), Reason> {
        let guard = || Reason::new(ReasonClass::Guard);
        let actor = session.principal;
        let (subject, after, cause) = match verb {
            SpaceVerb::Invite(_) | SpaceVerb::Withdraw(_) | SpaceVerb::Redeem(..) => {
                return Err(guard());
            }
            SpaceVerb::Grant(subject, role) => {
                if (subject == Subject::Everyone && role.is_owner())
                    || (role == Role::Sender && !self.sender_role_enabled)
                {
                    return Err(guard());
                }
                (subject, Some(role), ChangeCause::Grant)
            }
            SpaceVerb::Revoke(subject) => (subject, None, ChangeCause::Revoke),
            SpaceVerb::Leave => (Subject::Principal(actor), None, ChangeCause::Leave),
            SpaceVerb::Delete(confirm) => {
                if confirm != self.space_id() || self.other_owner(Subject::Principal(actor)) {
                    return Err(guard());
                }
                return Ok((proof, None));
            }
        };
        let before = self.store.members().get(subject).map(|m| m.role);
        if cause == ChangeCause::Leave && before.is_none() {
            return Err(guard());
        }
        if self.metadata.is_home {
            let personal = subject == Subject::Principal(super::PrincipalId(self.space_id()));
            if (personal && after != Some(Role::Owner))
                || (!personal && after.is_some_and(Role::can_read))
            {
                return Err(guard());
            }
        }
        if before == Some(Role::Owner) && after != before && !self.other_owner(subject) {
            return Err(guard());
        }
        let change = (before != after).then_some(MembershipChange {
            at: self.position + 1,
            by: Some(actor),
            subject,
            before,
            after,
            cause,
            evidence_digest: proof.map(|p| p.digest),
            surface: proof.map(|p| p.surface),
        });
        Ok((proof, change))
    }
}

/// Uniform DATA-61 refusal for a missing, deleted or inaccessible space.
pub fn not_found(event: &[u8]) -> Outcome {
    Outcome {
        event: Some(event.to_vec()),
        request: None,
        generation: 0,
        disposition: Disposition::Refused {
            reason: Reason::new(ReasonClass::NotFound),
        },
    }
}
