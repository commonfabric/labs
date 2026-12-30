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

use super::access::HandlerMembership;
use super::{
    ActEvidence, ChangeCause, MembershipChange, Role, Session, SignedReview, SpaceInstance,
    SpaceVerbId, Subject, VerifiedReview, invitations::InvitationState,
};

pub use commonfabric_core_store::schema::admin::SpaceVerb;

impl SpaceInstance {
    /// Settles one event. The directory handles missing targets with
    /// `not_found` to keep the response independent of space existence.
    pub fn invoke(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        client_event_id: &[u8],
        verb: SpaceVerb,
        evidence: Option<&SignedReview>,
        now_ms: i64,
    ) -> binding::Result<Outcome> {
        self.invoke_in(
            crypto,
            session,
            client_event_id,
            verb,
            evidence.map(ActEvidence::Challenge),
            now_ms,
            None,
        )
    }

    /// A directory can lend its active admission and sequencer for this turn.
    #[allow(clippy::too_many_arguments)]
    pub fn invoke_in(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        client_event_id: &[u8],
        verb: SpaceVerb,
        evidence: Option<ActEvidence<'_>>,
        now_ms: i64,
        writer: Option<(
            &mut commonfabric_core_store::events::ReadAdmission,
            &mut commonfabric_core_store::sequencer::SequencerState,
        )>,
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
        if session.acts_for && id.reviewed() {
            let mut out = not_found(client_event_id);
            out.disposition = Disposition::Refused {
                reason: Reason::new(ReasonClass::Evidence),
            };
            return Ok(out);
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
        let (call, state, held) = if let Some((admission, state)) = writer {
            let call = self.admit_call(
                actor,
                id as u32,
                Some(client_event_id),
                digest,
                now_ms,
                admission,
            )?;
            (call, Some(state), Some(admission))
        } else {
            (
                self.invocation(actor, id, Some(client_event_id), digest, now_ms)?,
                None,
                None,
            )
        };
        let settled = (|| {
            let decision = if verb == SpaceVerb::Leave {
                self.check(session, verb, None).map(|_| None)
            } else if !role.is_owner()
                && (matches!(verb, SpaceVerb::Withdraw(_))
                    || matches!(verb, SpaceVerb::Delete(_)) && evidence.is_none())
            {
                let missing = ReasonClass::missing_role(Some(role), Role::Owner);
                Err(Reason::new(missing))
            } else if matches!(verb, SpaceVerb::Withdraw(_)) {
                Ok(None)
            } else if matches!(verb, SpaceVerb::Delete(_)) && evidence.is_none() {
                // Without evidence of a gesture, an owner deletes only what no
                // other subject can read (SPACE-26).
                match self.shared(actor, now_ms) {
                    Ok(false) => self.check(session, verb, None).map(|_| None),
                    Ok(true) => Err(Reason::new(ReasonClass::Evidence)),
                    Err(class) => Err(Reason::new(class)),
                }
            } else {
                self.permit(crypto, session, verb, evidence, now_ms)
                    .and_then(|(proof, allowed)| {
                        if !matches!(verb, SpaceVerb::Invite(_)) {
                            self.check(session, verb, Some(proof))?;
                        }
                        Ok(Some((proof.into(), allowed)))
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
                let (proof, allowed) = review.expect("reviewed invitation");
                return self.issue(&call, args, allowed, proof);
            }
            let result = call.submit_in(
                &mut self.store,
                review.map(|(proof, _)| proof),
                None,
                state,
                |tx| {
                    match verb {
                        SpaceVerb::Grant(..) | SpaceVerb::Revoke(_) => {
                            tx.set_member(review.expect("reviewed change").1)?
                        }
                        SpaceVerb::Leave => tx.leave()?,
                        SpaceVerb::Delete(_) => tx.record_admin(AdminChange::Delete)?,
                        SpaceVerb::Withdraw(i) => tx.withdraw(i)?,
                        _ => unreachable!(),
                    }
                    Ok(Value::Unit)
                },
            );
            match result {
                Err(binding::Error::Format(_)) if id == SpaceVerbId::Withdraw => call.submit(
                    &mut self.store,
                    None,
                    Some(ReasonClass::Guard),
                    |_| unreachable!(),
                ),
                Ok(outcome) => {
                    self.refresh_members()?;
                    self.metadata.deleted = id == SpaceVerbId::Delete
                        && matches!(outcome.disposition, Disposition::Committed { .. });
                    Ok(outcome)
                }
                err => err,
            }
        })();
        if let Some(admission) = held {
            admission.release(&call.entry);
        }
        settled
    }

    pub fn handler_membership(&self, session: Session, role: Option<Role>) -> HandlerMembership {
        HandlerMembership::new(
            self.space_id(),
            self.metadata.is_home,
            self.store.members(),
            session,
            role,
        )
    }

    pub(super) fn owners(&self) -> impl Iterator<Item = super::PrincipalId> + '_ {
        self.queue_roles().filter_map(|(subject, _)| match subject {
            Subject::Principal(id) if self.role(id) == Some(Role::Owner) => Some(id),
            _ => None,
        })
    }

    fn other_owner(&self, subject: Subject) -> bool {
        self.owners().any(|id| Subject::Principal(id) != subject)
    }

    /// Whether anyone but `actor` can read something of the space: a subject
    /// other than `actor` with an entry of any role, a publication, or an
    /// active invitation. In a home space a `sender` entry does not count,
    /// since a sender there only delivers to its person (SPACE-13).
    fn shared(&self, actor: super::PrincipalId, now_ms: i64) -> Result<bool, ReasonClass> {
        let home = self.metadata.is_home;
        let entries = self
            .store
            .members()
            .snapshot()
            .ok_or(ReasonClass::Unavailable)?;
        let members = entries.iter().any(|e| {
            e.member.subject != Subject::Principal(actor)
                && !(home && e.member.role == Role::Sender)
        });
        let publications = self
            .store
            .list_publications()
            .map_err(|_| ReasonClass::Unavailable)?;
        let invited = self
            .invitations(actor, now_ms)?
            .iter()
            .any(|i| i.state == InvitationState::Active);
        Ok(members || !publications.is_empty() || invited)
    }

    // RULING-PENDING(SPACE-13). No transition may remove the final owner
    // or give a second principal read access to a personal space.
    fn check(
        &self,
        session: Session,
        verb: SpaceVerb,
        proof: Option<VerifiedReview>,
    ) -> Result<(Option<VerifiedReview>, Option<MembershipChange>), Reason> {
        transition(
            self.space_id(),
            self.metadata.is_home,
            self.position,
            session,
            verb,
            proof,
            |subject| self.store.members().get(subject).map(|m| m.role),
            |subject| self.other_owner(subject),
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn transition(
    space: [u8; 32],
    home: bool,
    position: u64,
    session: Session,
    verb: SpaceVerb,
    proof: Option<VerifiedReview>,
    prior: impl Fn(Subject) -> Option<Role>,
    other_owner: impl Fn(Subject) -> bool,
) -> Result<(Option<VerifiedReview>, Option<MembershipChange>), Reason> {
    let guard = || Reason::new(ReasonClass::Guard);
    let actor = session.principal;
    let (subject, after, cause) = match verb {
        SpaceVerb::Invite(_) | SpaceVerb::Withdraw(_) | SpaceVerb::Redeem(..) => {
            return Err(guard());
        }
        SpaceVerb::Grant(subject, role) => {
            if subject == Subject::Everyone && role.is_owner() {
                return Err(guard());
            }
            (subject, Some(role), ChangeCause::Grant)
        }
        SpaceVerb::Revoke(subject) => (subject, None, ChangeCause::Revoke),
        SpaceVerb::Leave => (Subject::Principal(actor), None, ChangeCause::Leave),
        SpaceVerb::Delete(confirm) => {
            if confirm != space || other_owner(Subject::Principal(actor)) {
                return Err(guard());
            }
            return Ok((proof, None));
        }
    };
    let before = prior(subject);
    if cause == ChangeCause::Leave && before.is_none() {
        return Err(guard());
    }
    if home {
        let personal = subject == Subject::Principal(super::PrincipalId(space));
        if (personal && after != Some(Role::Owner))
            || (!personal && after.is_some_and(Role::can_read))
        {
            return Err(guard());
        }
    }
    if before == Some(Role::Owner) && after != before && !other_owner(subject) {
        return Err(guard());
    }
    let change = (before != after).then_some(MembershipChange {
        at: position + 1,
        by: Some(actor),
        subject,
        before,
        after,
        cause,
        evidence_digest: proof.map(|p| p.digest),
        pattern: None,
        surface: proof.map(|p| p.surface),
    });
    Ok((proof, change))
}

/// Uniform DATA-61 refusal for a missing, deleted or inaccessible space.
pub fn not_found(event: &[u8]) -> Outcome {
    Outcome {
        not_kept: vec![],
        observation: None,
        event: Some(event.to_vec()),
        request: None,
        generation: 0,
        disposition: Disposition::Refused {
            reason: Reason::new(ReasonClass::NotFound),
        },
    }
}
