//! Template-free reviewed gestures for the reserved instance.
// RULING-PENDING(SPACE-18).
// RULING-PENDING(SPACE-25).

use commonfabric_core_ir::{
    bundle::content_hash,
    identity::{Cause, SiteId, mint},
};
use commonfabric_core_kernel::trusted::{SessionCrypto, VerifiedSigner};
use commonfabric_core_store::{
    binding::Error,
    schema::outcome::{Detail, Reason, ReasonClass},
};

use super::{PrincipalId, Record, Session, SpaceInstance};

/// Permanent handler identifiers within the reserved instance.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u32)]
pub enum SpaceVerbId {
    Grant = 1,
    Revoke = 2,
    Leave = 3,
    Delete = 4,
    Invite = 5,
    Recover = 6,
    Withdraw = 7,
    Redeem = 8,
    Instantiate = 9,
    Bind = 10,
    Remove = 11,
    Forget = 12,
    Branch = 13,
    Merge = 14,
    Discard = 15,
    Undo = 16,
}

/// Surface on which the person reviewed the complete arguments.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ReviewSurface {
    Shell = 1,
    Terminal = 2,
}

/// Client-supplied fields covered by the session signature.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Review {
    pub space_id: [u8; 32],
    pub verb_id: SpaceVerbId,
    pub args_digest: [u8; 32],
    pub nonce: [u8; 32],
    pub gesture_time_ms: i64,
    pub surface: ReviewSurface,
}

/// Encodes the fixed-width signing domain with little-endian wire integers.
pub fn space_review_signing_bytes(review: &Review) -> Vec<u8> {
    let mut bytes = b"cf-space-review/v1\0".to_vec();
    bytes.extend(review.space_id);
    bytes.extend((review.verb_id as u32).to_le_bytes());
    bytes.extend(review.args_digest);
    bytes.extend(review.nonce);
    bytes.extend(review.gesture_time_ms.to_le_bytes());
    bytes.push(review.surface as u8);
    bytes
}

/// Evidence supplied by the client, including the exact signed fields.
#[derive(Clone, Debug)]
pub struct ReviewEvidence {
    pub review: Review,
    pub signature: Vec<u8>,
}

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

/// Facts bound to a nonce in this space's journal. A consumption record
/// removes it from the live index on every replay.
#[derive(Clone, Copy)]
pub(super) struct Issued {
    pub principal: PrincipalId,
    pub verb: SpaceVerbId,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Observations recorded on a reviewed change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedReview {
    pub(super) nonce: [u8; 32],
    pub digest: [u8; 32],
    pub surface: ReviewSurface,
}

/// Exclusive access to the review journal of a single open space.
pub struct ReviewNonceStore<'a>(&'a mut SpaceInstance);

impl SpaceVerbId {
    fn reviewed(self) -> bool {
        matches!(
            self,
            Self::Grant | Self::Revoke | Self::Delete | Self::Invite | Self::Recover
        )
    }
}

impl SpaceInstance {
    /// Borrows this space's review service for the duration of a request.
    pub fn reviews(&mut self) -> ReviewNonceStore<'_> {
        ReviewNonceStore(self)
    }

    /// Checks signed fields before the verb stages its change. The writer
    /// stays exclusive until the settlement consumes the verified nonce.
    pub(super) fn verify(
        &self,
        crypto: &dyn SessionCrypto,
        session: Session,
        verb: SpaceVerbId,
        args_digest: [u8; 32],
        evidence: Option<&ReviewEvidence>,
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
        VerifiedSigner::verify(
            crypto,
            session.session_signing_key,
            &bytes,
            &evidence.signature,
        )
        .ok_or_else(invalid)?;
        if review.space_id != self.space_id() {
            return Err(field(1));
        }
        if review.verb_id != verb || !verb.reviewed() {
            return Err(field(2));
        }
        if review.args_digest != args_digest {
            return Err(field(3));
        }
        let issued = self.nonces.get(&review.nonce).ok_or_else(|| field(4))?;
        if issued.principal != session.principal
            || issued.verb != verb
            || now_ms > issued.expires_at_ms
        {
            return Err(field(4));
        }
        if !(issued.issued_at_ms..=now_ms).contains(&review.gesture_time_ms) {
            return Err(field(5));
        }
        bytes.extend_from_slice(&evidence.signature);
        Ok(VerifiedReview {
            nonce: review.nonce,
            digest: content_hash(&bytes),
            surface: review.surface,
        })
    }
}

impl ReviewNonceStore<'_> {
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
        if space.space_id() != space_id || space.role(principal).is_none() {
            return Err(refuse(ReasonClass::NotFound));
        }
        if acts_for || !verb_id.reviewed() {
            return Err(refuse(ReasonClass::Evidence));
        }
        let expires_at_ms = now_ms
            .checked_add(ttl_ms)
            .filter(|&end| end > now_ms)
            .ok_or_else(|| refuse(ReasonClass::Invalid))?;
        // The byte position increases for every durable issue, including
        // after a restore. The space mint keeps future challenges private.
        let id = mint(
            &space.store.space_identity()?,
            &Cause::Created {
                ingress: space.journal.position()?,
                site: SiteId(content_hash(b"cf-space-review-nonce/v1")),
                ordinal: 0,
            },
        );
        let nonce = *id.as_bytes();
        space.commit(Record::Issue(
            nonce,
            Issued {
                principal,
                verb: verb_id,
                issued_at_ms: now_ms,
                expires_at_ms,
            },
        ))?;
        Ok(ReviewNonce {
            nonce,
            expires_at_ms,
        })
    }

    /// Commits a standalone review claim. Membership verbs use `invoke`
    /// to include the change and outcome in the same journal record.
    pub fn verify_and_consume_evidence(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        verb: SpaceVerbId,
        args_digest: [u8; 32],
        evidence: Option<&ReviewEvidence>,
        now_ms: i64,
    ) -> Result<VerifiedReview, ReviewError> {
        if self.0.role(session.principal).is_none() {
            return Err(ReviewError::Refused(Reason::new(ReasonClass::NotFound)));
        }
        let proof = self
            .0
            .verify(crypto, session, verb, args_digest, evidence, now_ms)
            .map_err(ReviewError::Refused)?;
        self.0.commit(Record::Consume(proof.nonce))?;
        Ok(proof)
    }
}
