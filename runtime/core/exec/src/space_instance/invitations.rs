//! Invitation calls under the space writer lock. The store owns the grant,
//! use and original result. A prepared call binds that transaction to its
//! client event and review nonce across a stop between journal syncs.

use std::collections::HashMap;

use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::SessionCrypto;
use commonfabric_core_store::{
    binding::{self, Error},
    invitations::{self as store, Actor, Issue},
    schema::{
        Value,
        outcome::{Disposition, Outcome, Positions, Reason, ReasonClass, Shown},
    },
};

use super::{
    ChangeCause, MembershipChange, PrincipalId, Record, ReviewError, ReviewEvidence, Role, Session,
    SpaceInstance, SpaceVerb, SpaceVerbId, Subject, VerifiedReview, not_found,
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

#[derive(Clone, Copy)]
pub(super) struct Pending {
    pub actor: PrincipalId,
    pub verb: SpaceVerbId,
    pub event: [u8; 32],
    pub generation: u64,
    pub id: InvitationId,
    pub proof: Option<VerifiedReview>,
}

impl Pending {
    fn key(self) -> EventKey {
        (self.actor, self.verb, self.event)
    }
}

/// A retry can settle without advancing the store's membership position.
#[derive(Clone, Copy)]
pub(super) enum Resolution {
    Cancel,
    Refused,
    Repeat,
    Applied,
    Redemption(Option<Role>, Role),
}

type EventKey = (PrincipalId, SpaceVerbId, [u8; 32]);

#[derive(Clone, Copy)]
struct Receipt {
    id: Option<InvitationId>,
    position: u64,
    generation: u64,
}

#[derive(Default)]
pub(super) struct Sharing {
    settings: InvitationSettings,
    pending: Option<Pending>,
    receipts: HashMap<EventKey, Receipt>,
    redeemed: HashMap<(PrincipalId, InvitationId), u64>,
}

const INVALID: Error = Error::Format("Inconsistent invitation settlement");

impl Sharing {
    pub(super) fn prepare(&mut self, call: Pending) -> binding::Result<()> {
        if self.pending.is_some()
            || self.receipts.contains_key(&call.key())
            || !matches!(
                (call.verb, call.proof),
                (SpaceVerbId::Invite, Some(_))
                    | (SpaceVerbId::Redeem | SpaceVerbId::Withdraw, None)
            )
        {
            return Err(INVALID);
        }
        self.pending = Some(call);
        Ok(())
    }
}

fn valid_event(event: &[u8]) -> bool {
    (16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&event.len())
}

fn refused(class: ReasonClass) -> ReviewError {
    ReviewError::Refused(Reason::new(class))
}

impl SpaceInstance {
    // Keep the principal result in the store. The event journal supplies
    // the original generation and position even across a restore.
    pub(super) fn invoke_invitation(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        event: &[u8],
        verb: SpaceVerb<'_>,
        evidence: Option<&ReviewEvidence>,
        now_ms: i64,
    ) -> binding::Result<Outcome> {
        let result = match verb {
            SpaceVerb::Invite(args) => self
                .invite(crypto, session, event, args, evidence, now_ms)
                .map(|()| Value::Unit),
            SpaceVerb::Withdraw(id) => self.withdraw(session, event, id).map(|()| Value::Unit),
            SpaceVerb::Redeem(id, secret) => {
                let Ok(joined) = self.redeem(session, event, id, secret, now_ms) else {
                    return Ok(not_found(event));
                };
                let mut fields =
                    std::collections::BTreeMap::from([(1, Value::Enum(joined.role as u32))]);
                if let Some(root) = joined.root_instance {
                    fields.insert(2, Value::Ref(root));
                }
                Ok(Value::Record(fields))
            }
            _ => return Err(INVALID),
        };
        let key = (session.principal, verb.id(), content_hash(event));
        let receipt = self.sharing.receipts.get(&key);
        let generation = receipt
            .map(|r| r.generation)
            .or_else(|| {
                self.receipts
                    .get(&(key.0, key.1, key.2.to_vec()))
                    .map(|r| r.generation)
            })
            .unwrap_or(self.metadata.generation);
        let disposition = match result {
            Ok(value) => {
                let receipt = receipt.ok_or(INVALID)?;
                Disposition::Committed {
                    positions: Positions {
                        space: receipt.position,
                        user: None,
                    },
                    result: Shown::Value(value),
                    minted: vec![],
                }
            }
            Err(ReviewError::Refused(reason)) if reason.class() == ReasonClass::NotFound => {
                return Ok(not_found(event));
            }
            Err(ReviewError::Refused(reason)) => Disposition::Refused { reason },
            Err(ReviewError::Store(error)) => return Err(error),
        };
        Ok(Outcome {
            event: Some(event.to_vec()),
            request: None,
            generation,
            disposition,
        })
    }

    /// Sets the deployment's lifetime bound and explicit open-invitation opt-in
    /// for this writer. The default admits no new issuance.
    pub fn set_invitation_settings(&mut self, settings: InvitationSettings) {
        self.sharing.settings = settings;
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
        store::preview_invitation(
            &self.store,
            self.space_id(),
            Actor {
                principal: session.principal,
                acts_for: session.acts_for,
            },
            id,
            secret,
            self.metadata.root_lineage.map(|id| id.0),
            now_ms,
        )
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
        let actor = session.principal;
        let Some(mut call) = self.owner_call(session, event, SpaceVerbId::Invite, args.id)? else {
            return Ok(());
        };
        if self.metadata.is_home {
            return self.reject_owner_call(call, Reason::new(ReasonClass::Guard));
        }
        match self.verify(
            crypto,
            session,
            call.verb,
            args.args_digest(),
            evidence,
            now_ms,
        ) {
            Ok(proof) => call.proof = Some(proof),
            Err(reason) => return self.reject_owner_call(call, reason),
        }
        let issue = Issue {
            issuer: actor,
            acts_for: session.acts_for,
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
        self.commit(Record::Prepare(call))?;
        let space = self.space_id();
        let result = store::issue_invitation(
            &mut self.store,
            space,
            (issue, args.secret),
            self.sharing.settings,
            now_ms,
        );
        self.finish_owner_call(actor, result, Resolution::Applied)
    }

    /// Withdraws on a direct owner's request without a review gesture.
    pub fn withdraw(
        &mut self,
        session: Session,
        event: &[u8],
        id: InvitationId,
    ) -> Result<(), ReviewError> {
        let Some(call) = self.owner_call(session, event, SpaceVerbId::Withdraw, id)? else {
            return Ok(());
        };
        let Some(invitation) = store::invitations(&self.store, call.actor, 0)?
            .into_iter()
            .find(|item| item.id == id)
        else {
            return self.reject_owner_call(call, Reason::new(ReasonClass::Guard));
        };
        let resolution = if invitation.withdrawn_at_position.is_some() {
            Resolution::Repeat
        } else {
            Resolution::Applied
        };
        self.commit(Record::Prepare(call))?;
        let result = store::withdraw_invitation(&mut self.store, call.actor, id);
        self.finish_owner_call(call.actor, result, resolution)
    }

    fn owner_call(
        &self,
        session: Session,
        event: &[u8],
        verb: SpaceVerbId,
        id: InvitationId,
    ) -> Result<Option<Pending>, ReviewError> {
        let actor = session.principal;
        self.invitation_owner(actor).map_err(refused)?;
        if session.acts_for {
            return Err(refused(ReasonClass::Evidence));
        }
        if !valid_event(event) {
            return Err(refused(ReasonClass::Invalid));
        }
        let call = Pending {
            actor,
            verb,
            id,
            event: content_hash(event),
            generation: self.metadata.generation,
            proof: None,
        };
        if let Some(Outcome {
            disposition: Disposition::Refused { reason },
            ..
        }) = self.receipts.get(&(actor, verb, call.event.to_vec()))
        {
            return Err(ReviewError::Refused(reason.clone()));
        }
        match self.sharing.receipts.get(&call.key()).map(|r| r.id) {
            Some(Some(_)) => Ok(None),
            Some(None) => Err(refused(ReasonClass::Guard)),
            None => Ok(Some(call)),
        }
    }

    // Before a store transaction there is only a refusal to settle. Keep
    // the review nonce available for a distinct, corrected event.
    fn reject_owner_call(&mut self, call: Pending, reason: Reason) -> Result<(), ReviewError> {
        self.commit(Record::Settlement {
            actor: call.actor,
            verb: call.verb,
            receipt: Box::new(Outcome {
                event: Some(call.event.to_vec()),
                request: None,
                generation: call.generation,
                disposition: Disposition::Refused {
                    reason: reason.clone(),
                },
            }),
            proof: None,
            change: None,
        })?;
        Err(ReviewError::Refused(reason))
    }

    fn finish_owner_call(
        &mut self,
        actor: PrincipalId,
        result: binding::Result<()>,
        applied: Resolution,
    ) -> Result<(), ReviewError> {
        match result {
            Ok(()) => Ok(self.commit(Record::Resolve(applied))?),
            Err(Error::Format(_)) if self.store.members().entries(actor).is_ok() => {
                self.commit(Record::Resolve(Resolution::Refused))?;
                Err(refused(ReasonClass::Guard))
            }
            Err(error) => {
                self.fenced = true;
                Err(error.into())
            }
        }
    }

    /// Redeems without a membership prerequisite. Each retry authenticates
    /// the presented terms against the store's original principal receipt.
    pub fn redeem(
        &mut self,
        session: Session,
        event: &[u8],
        id: InvitationId,
        secret: Option<&[u8]>,
        now_ms: i64,
    ) -> Result<Redeemed, ReasonClass> {
        // RULING-PENDING(SHARE-9)
        let miss = ReasonClass::NotFound;
        if self.fenced
            || self.deleted()
            || self.metadata.is_home
            || session.acts_for
            || !valid_event(event)
        {
            return Err(miss);
        }
        let actor = session.principal;
        let call = Pending {
            actor,
            verb: SpaceVerbId::Redeem,
            event: content_hash(event),
            generation: self.metadata.generation,
            id,
            proof: None,
        };
        let previous = self.sharing.receipts.get(&call.key()).copied();
        if previous.is_some_and(|prior| prior.id != Some(id)) {
            return Err(miss);
        }
        let repeat = self.sharing.redeemed.contains_key(&(actor, id));
        if !repeat && self.invitation(session, id, secret, now_ms).is_none() {
            return Err(miss);
        }
        let subject = Subject::Principal(actor);
        let before = self.store.members().get(subject).map(|m| m.role);
        if previous.is_none() {
            self.commit(Record::Prepare(call)).map_err(|_| miss)?;
        }
        let space = self.space_id();
        let result = store::redeem_invitation(
            &mut self.store,
            space,
            actor,
            session.acts_for,
            id,
            secret,
            now_ms,
        );
        if previous.is_none() {
            let resolution = match result {
                Ok(_) if repeat => Resolution::Repeat,
                Ok(value) => Resolution::Redemption(before, value.role),
                Err(_) if self.store.members().entries(actor).is_ok() => Resolution::Refused,
                Err(_) => {
                    self.fenced = true;
                    return Err(miss);
                }
            };
            self.commit(Record::Resolve(resolution)).map_err(|_| miss)?;
        }
        result
            .map(|r| Redeemed {
                role: r.role,
                root_instance: r.root,
            })
            .map_err(|_| miss)
    }

    pub(super) fn resolve_invitation(&mut self, resolution: Resolution) -> binding::Result<()> {
        let call = self.sharing.pending.take().ok_or(INVALID)?;
        match resolution {
            Resolution::Cancel => return Ok(()),
            Resolution::Refused | Resolution::Repeat => {}
            Resolution::Applied => {
                if let Some(proof) = call.proof {
                    self.consume(proof.nonce)?;
                }
                self.position += 1;
            }
            Resolution::Redemption(before, after) => {
                if self
                    .sharing
                    .redeemed
                    .insert((call.actor, call.id), self.position + 1)
                    .is_some()
                {
                    return Err(INVALID);
                }
                self.index_change(MembershipChange {
                    at: self.position + 1,
                    by: call.actor,
                    subject: Subject::Principal(call.actor),
                    before,
                    after: Some(after),
                    cause: ChangeCause::Redemption(call.id),
                    evidence_digest: None,
                    surface: None,
                })?;
            }
        }
        // A removed redeemer can still retry. Its receipt must reveal no
        // subsequent activity in the membership or invitation journals.
        let position =
            if call.verb == SpaceVerbId::Redeem && matches!(resolution, Resolution::Repeat) {
                *self
                    .sharing
                    .redeemed
                    .get(&(call.actor, call.id))
                    .ok_or(INVALID)?
            } else {
                self.position
            };
        let result = (!matches!(resolution, Resolution::Refused)).then_some(call.id);
        self.sharing.receipts.insert(
            call.key(),
            Receipt {
                id: result,
                position,
                generation: call.generation,
            },
        );
        Ok(())
    }

    // Check both sides of a restore before publishing the writer. Restoring
    // a pre-issue database with a missing invitation sidecar can otherwise
    // leave a valid member relation beside receipts for absent invitations.
    pub(super) fn check_invitation_projection(&self) -> binding::Result<()> {
        if self.deleted() {
            return Ok(());
        }
        let owner = self.owners().next().ok_or(INVALID)?;
        let list: HashMap<_, _> = store::invitations(&self.store, owner, 0)?
            .into_iter()
            .map(|item| (item.id, item))
            .collect();
        let mut issued = 0;
        for ((actor, verb, _), receipt) in &self.sharing.receipts {
            let Some(id) = receipt.id else { continue };
            let item = list.get(&id).ok_or(INVALID)?;
            match verb {
                SpaceVerbId::Invite => {
                    if item.issuer != *actor || item.created_at_position != receipt.position {
                        return Err(INVALID);
                    }
                    issued += 1;
                }
                SpaceVerbId::Withdraw
                    if item
                        .withdrawn_at_position
                        .is_none_or(|p| p > receipt.position) =>
                {
                    return Err(INVALID);
                }
                _ => {}
            }
        }
        let redeemed = store::redemptions(&self.store, owner)?;
        if list.len() != issued
            || redeemed.len() != self.sharing.redeemed.len()
            || redeemed.iter().any(|r| {
                self.sharing.redeemed.get(&(r.principal, r.invitation_id)) != Some(&r.position)
            })
        {
            return Err(INVALID);
        }
        Ok(())
    }

    // An interrupted call has exactly one possible store position. A stop
    // before that transaction leaves the event and review available for retry.
    pub(super) fn recover_invitation(&mut self) -> binding::Result<()> {
        let Some(call) = self.sharing.pending else {
            return Ok(());
        };
        let next = self.position + 1;
        let resolution = match call.verb {
            SpaceVerbId::Invite | SpaceVerbId::Withdraw => {
                let applied = store::invitations(&self.store, call.actor, 0)?
                    .iter()
                    .any(|i| {
                        i.id == call.id
                            && if call.verb == SpaceVerbId::Invite {
                                i.issuer == call.actor && i.created_at_position == next
                            } else {
                                i.withdrawn_at_position == Some(next)
                            }
                    });
                if applied {
                    Resolution::Applied
                } else {
                    Resolution::Cancel
                }
            }
            SpaceVerbId::Redeem => {
                let owner = self.owners().next().ok_or(INVALID)?;
                match store::membership_change(&self.store, owner, next)? {
                    Some(change)
                        if change.principal == call.actor
                            && change.cause == store::ChangeCause::Redemption(call.id) =>
                    {
                        Resolution::Redemption(change.before, change.after)
                    }
                    Some(_) => return Err(INVALID),
                    None => Resolution::Cancel,
                }
            }
            _ => return Err(INVALID),
        };
        self.commit(Record::Resolve(resolution))
    }
}
