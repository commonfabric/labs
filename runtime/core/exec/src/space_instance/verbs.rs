//! SPACE-17 through SPACE-23. Each call holds the writer from the current
//! role check through publication of the settled outcome.

use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::SessionCrypto;
use commonfabric_core_store::{
    binding,
    schema::{
        Value,
        outcome::{Disposition, Outcome, Positions, Reason, ReasonClass, Shown},
    },
};

use super::{
    ChangeCause, InvitationId, Invite, MembershipChange, Record, ReviewEvidence, Role, Session,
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
        if matches!(
            verb,
            SpaceVerb::Invite(_) | SpaceVerb::Withdraw(_) | SpaceVerb::Redeem(..)
        ) {
            return self.invoke_invitation(
                crypto,
                session,
                client_event_id,
                verb,
                evidence,
                now_ms,
            );
        }
        let actor = session.principal;
        let Some(role) = self.role(actor) else {
            return Ok(not_found(client_event_id));
        };
        let mut receipt = Outcome {
            event: Some(client_event_id.to_vec()),
            request: None,
            generation: self.metadata.generation,
            disposition: Disposition::Refused {
                reason: Reason::new(ReasonClass::Invalid),
            },
        };
        if !(16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&client_event_id.len()) {
            return Ok(receipt);
        }
        let id = verb.id();
        if let Some(previous) = self.receipts.get(&(actor, id, client_event_id.to_vec())) {
            return Ok(previous.clone());
        }
        let decision = if session.acts_for {
            Err(Reason::new(ReasonClass::Evidence))
        } else if verb == SpaceVerb::Leave {
            self.check(session, verb, None)
        } else if !role.is_owner() {
            Err(Reason::new(ReasonClass::Policy))
        } else {
            self.verify(crypto, session, id, verb.args_digest(), evidence, now_ms)
                .and_then(|proof| self.check(session, verb, Some(proof)))
        };
        let (proof, change) = match decision {
            Ok((proof, change)) => {
                let position =
                    self.position + u64::from(change.is_some() || id == SpaceVerbId::Delete);
                receipt.disposition = Disposition::Committed {
                    positions: Positions {
                        space: position,
                        user: None,
                    },
                    result: Shown::Value(Value::Unit),
                    minted: vec![],
                };
                (proof, change)
            }
            Err(reason) => {
                receipt.disposition = Disposition::Refused { reason };
                (None, None)
            }
        };
        self.commit(Record::Settlement {
            actor,
            verb: id,
            receipt: Box::new(receipt.clone()),
            proof,
            change,
        })?;
        Ok(receipt)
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
            by: actor,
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
