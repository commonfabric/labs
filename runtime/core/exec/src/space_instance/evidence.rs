//! Template-free reviewed gestures for the reserved instance.
// RULING-PENDING(SPACE-18).
// RULING-PENDING(SPACE-25).

use commonfabric_core_ir::{
    bundle::content_hash,
    identity::{Cause, SiteId, mint},
};
use commonfabric_core_kernel::trusted::SessionCrypto;
use commonfabric_core_store::{
    binding::Error,
    schema::outcome::{Detail, Reason, ReasonClass},
};

use super::{PrincipalId, Session, SpaceInstance, SpaceVerb};
use commonfabric_core_kernel::trusted::interaction::{Act, ActRefusal, SignedAct};

/// Authenticated session interaction or a signature over a server challenge.
pub enum ActEvidence<'a> {
    Interaction {
        signed: SignedAct,
        nonce: [u8; 32],
        digest: [u8; 32],
    },
    Challenge(&'a SignedReview),
}

pub use commonfabric_core_store::schema::admin::{
    Review, ReviewSurface, SignedReview, SpaceVerbId, space_review_signing_bytes,
};

/// Nonce and inclusive deadline returned by a successful review request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewNonce {
    pub nonce: [u8; 32],
    pub expires_at_ms: i64,
}

/// Distinguishes a protocol refusal from an indeterminate storage failure.
#[derive(Debug)]
pub enum ReviewError {
    Refused(Reason),
    Store(Error),
}

impl From<Error> for ReviewError {
    fn from(error: Error) -> Self {
        Self::Store(error)
    }
}

/// Observations recorded on a reviewed change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedReview {
    pub(super) nonce: [u8; 32],
    pub digest: [u8; 32],
    pub surface: ReviewSurface,
}

impl From<VerifiedReview> for commonfabric_core_store::space::VerifiedReview {
    fn from(proof: VerifiedReview) -> Self {
        Self {
            nonce: proof.nonce,
            evidence: commonfabric_core_store::members::Evidence {
                digest: proof.digest,
                surface: proof.surface,
            },
        }
    }
}

/// Exclusive access to the review service of one open space.
pub struct ReviewNonceStore<'a>(&'a mut SpaceInstance);

impl SpaceInstance {
    /// Borrows this space's review service for the duration of a request.
    pub fn reviews(&mut self) -> ReviewNonceStore<'_> {
        ReviewNonceStore(self)
    }

    /// A challenge signs the digest of the canonical terms. An interaction
    /// carries the terms themselves. Both authorize the same change at commit.
    pub(super) fn permit<'a>(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        verb: SpaceVerb<'a>,
        evidence: Option<ActEvidence<'_>>,
        now_ms: i64,
    ) -> Result<
        (
            VerifiedReview,
            commonfabric_core_store::space::Permitted<'a>,
        ),
        Reason,
    > {
        let role = self.role(session.principal);
        let invalid = || Reason::new(ReasonClass::Evidence);
        let change = Act {
            space: self.space_id(),
            verb: verb.id() as u32,
            terms: verb.arguments(),
        };
        // Report a missing role before inspecting a challenge supplied by
        // someone who cannot make the change. The challenge must authenticate
        // these exact terms before the permission leaves this function.
        let shown = match &evidence {
            Some(ActEvidence::Challenge(_)) => std::slice::from_ref(&change),
            Some(ActEvidence::Interaction { signed, .. }) => std::slice::from_ref(&signed.act),
            None => &[],
        };
        let allowed =
            commonfabric_core_store::space::Permitted::check(change.space, verb, role, shown)
                .map_err(|error| match error {
                    ActRefusal::Role => {
                        Reason::new(ReasonClass::missing_role(role, super::Role::Owner))
                    }
                    ActRefusal::Evidence => invalid(),
                })?;
        let proof = match evidence.ok_or_else(invalid)? {
            ActEvidence::Challenge(record) => self.verify(
                crypto,
                session,
                verb.id(),
                content_hash(&change.terms),
                Some(record),
                now_ms,
            )?,
            ActEvidence::Interaction {
                signed,
                nonce,
                digest,
            } => {
                let surface = match signed.surface {
                    1 => ReviewSurface::Shell,
                    2 => ReviewSurface::Terminal,
                    3 => ReviewSurface::Native,
                    _ => return Err(invalid()),
                };
                if session.acts_for || signed.until_ms < now_ms as u64 || !verb.id().reviewed() {
                    return Err(invalid());
                }
                let claim = commonfabric_core_store::space::ReviewNonce {
                    nonce,
                    space: change.space,
                    principal: session.principal,
                    verb: change.verb,
                    expires_at_ms: i64::try_from(signed.until_ms).map_err(|_| invalid())?,
                };
                let unavailable = |_| Reason::new(ReasonClass::Unavailable);
                self.store
                    .register_act(claim, now_ms)
                    .map_err(unavailable)?;
                if self
                    .store
                    .review_nonce(nonce, now_ms)
                    .map_err(unavailable)?
                    != Some(claim)
                {
                    return Err(invalid());
                }
                VerifiedReview {
                    nonce,
                    digest,
                    surface,
                }
            }
        };
        Ok((proof, allowed))
    }

    /// Checks signed fields before the verb stages its change. The writer
    /// stays exclusive until the settlement consumes the verified nonce.
    pub(super) fn verify(
        &self,
        crypto: &dyn SessionCrypto,
        session: Session,
        verb: SpaceVerbId,
        args_digest: [u8; 32],
        evidence: Option<&SignedReview>,
        now_ms: i64,
    ) -> Result<VerifiedReview, Reason> {
        let invalid = || Reason::new(ReasonClass::Evidence);
        let field = |id| Reason::detailed(Detail::Field(id));
        if session.acts_for {
            return Err(invalid());
        }
        let evidence = evidence.ok_or_else(invalid)?;
        let review = evidence.review;
        let mut bytes = space_review_signing_bytes(&review);
        if !crypto.verify_principal(
            &session.session_signing_key,
            &evidence.key,
            &commonfabric_core_identity::cose::to_be_signed(&bytes),
            &evidence.signature,
        ) {
            return Err(invalid());
        }
        if review.space_id != self.space_id() {
            return Err(field(1));
        }
        if review.verb_id != verb || !verb.reviewed() {
            return Err(field(2));
        }
        if review.args_digest != args_digest {
            return Err(field(3));
        }
        let issued = self
            .store
            .review_nonce(review.nonce, now_ms)
            .map_err(|_| Reason::new(ReasonClass::Unavailable))?
            .ok_or_else(|| field(4))?;
        if issued.space != review.space_id
            || issued.principal != session.principal
            || issued.verb != verb as u32
            || now_ms > issued.expires_at_ms
        {
            return Err(field(4));
        }
        // `now_ms` is within the life of the claim, on the server's clock. The
        // signed time is the device's and decides nothing here.
        bytes.extend_from_slice(&evidence.signature);
        Ok(VerifiedReview {
            nonce: review.nonce,
            digest: content_hash(&bytes),
            surface: review.surface,
        })
    }
}

impl ReviewNonceStore<'_> {
    /// Imports a grant challenge from the creator's live session before publication.
    pub fn register_creation_grant(
        &mut self,
        nonce: commonfabric_core_store::space::ReviewNonce,
        now: i64,
    ) -> Result<(), Error> {
        if nonce.space != self.0.space_id()
            || nonce.principal != self.0.founder
            || nonce.verb != SpaceVerbId::Grant as u32
        {
            return Err(Error::Format("Invalid creation grant"));
        }
        self.0.store.issue_review_nonce(nonce, now)
    }

    /// Records a challenge scoped to the space, verb and direct principal.
    pub fn issue_nonce(
        &mut self,
        space_id: [u8; 32],
        verb_id: SpaceVerbId,
        principal: PrincipalId,
        acts_for: bool,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<ReviewNonce, ReviewError> {
        let space = &mut *self.0;
        let refuse = |class| ReviewError::Refused(Reason::new(class));
        if space.space_id() != space_id || space.role(principal) != Some(super::Role::Owner) {
            return Err(refuse(ReasonClass::NotFound));
        }
        if acts_for || !verb_id.reviewed() {
            return Err(refuse(ReasonClass::Evidence));
        }
        let expires_at_ms = now_ms
            .checked_add(ttl_ms)
            .filter(|&end| end > now_ms)
            .ok_or_else(|| refuse(ReasonClass::Invalid))?;
        let ingress = space.admission(principal)?.ingress();
        let id = mint(
            &space.store.space_identity()?,
            &Cause::Created {
                ingress,
                site: SiteId(content_hash(b"cf-space-review-nonce/v1")),
                ordinal: 0,
            },
        );
        let nonce = *id.as_bytes();
        space.store.issue_review_nonce(
            commonfabric_core_store::space::ReviewNonce {
                nonce,
                space: space_id,
                principal,
                verb: verb_id as u32,
                expires_at_ms,
            },
            now_ms,
        )?;
        Ok(ReviewNonce {
            nonce,
            expires_at_ms,
        })
    }

    /// Commits a standalone review claim. Membership verbs use `invoke`
    /// to include the change and outcome in the same transaction.
    pub fn verify_and_consume_evidence(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        verb: SpaceVerbId,
        args_digest: [u8; 32],
        evidence: Option<&SignedReview>,
        now_ms: i64,
    ) -> Result<VerifiedReview, ReviewError> {
        if self.0.role(session.principal).is_none() {
            return Err(ReviewError::Refused(Reason::new(ReasonClass::NotFound)));
        }
        let proof = self
            .0
            .verify(crypto, session, verb, args_digest, evidence, now_ms)
            .map_err(ReviewError::Refused)?;
        let input = self
            .0
            .invocation(session.principal, verb, None, args_digest, now_ms)?;
        input.submit(&mut self.0.store, Some(proof.into()), None, |_| {
            Ok(commonfabric_core_store::schema::Value::Unit)
        })?;
        Ok(proof)
    }
}
