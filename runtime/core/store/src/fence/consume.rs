//! Consumes single-use evidence at its owning space before local execution.

use std::marker::PhantomData;

use rusqlite::params;
use sha2::{Digest, Sha256};

use crate::{
    binding::{self, Store},
    labels::{ConsumedClaim, LabelStore},
    log::{EventOutcome, PlaneRecord, RemoteBasisEntry},
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    two_commit::SpaceId,
};

use super::{
    AuthorityDids, FenceError, FenceIdentity, Submission, coordinator::commit, label_error,
    statement,
};

/// The request ID identifies one consuming invocation across redeliveries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpendRequest {
    pub space_id: SpaceId,
    pub generation: u64,
    pub claim: ConsumedClaim,
    pub request_id: [u8; 32],
}

/// Proof of a committed authority event. Its position survives retry and log trimming.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpendReceipt {
    pub space_id: SpaceId,
    pub generation: u64,
    pub position: u64,
    pub claim: ConsumedClaim,
    pub request_id: [u8; 32],
    /// The authority's public key. The signature does not cover it.
    pub key: Vec<u8>,
    /// The signature alone.
    pub signature: Vec<u8>,
}

impl SpendReceipt {
    fn payload(&self, did: &str) -> Vec<u8> {
        let mut bytes = statement(
            b"cf-row-fence/spend/v2\0",
            did,
            self.space_id,
            self.generation,
            self.position,
        );
        bytes.extend(self.claim.class.to_be_bytes());
        bytes.extend(self.claim.id);
        bytes.extend(self.request_id);
        bytes
    }

    /// Checks the expected request and signer before accepting the remote outcome.
    pub fn verify<I: FenceIdentity>(
        &self,
        request: &SpendRequest,
        did: &str,
    ) -> Result<RemoteBasisEntry, FenceError> {
        if self.space_id != request.space_id
            || self.generation != request.generation
            || self.claim != request.claim
            || self.request_id != request.request_id
            || self.position == 0
        {
            return Err(FenceError::RequestMismatch);
        }
        if !I::verify(did, &self.key, &self.payload(did), &self.signature) {
            return Err(FenceError::InvalidSignature);
        }
        Ok(RemoteBasisEntry {
            space_id: self.space_id,
            generation: self.generation,
            position: self.position,
        })
    }
}

/// Only the original request can retrieve a committed claim's receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SpendResult {
    Committed(SpendReceipt),
    AlreadySpent,
}

/// Accepts authorized consuming events through the authority's single writer.
pub struct AuthorityConsumer<I>(PhantomData<I>);

impl<I: FenceIdentity> AuthorityConsumer<I> {
    /// Commits the admitted event, claim ledger entry and permanent retry index
    /// in one batch. The host authenticates and authorizes the event first.
    pub fn spend_claim(
        authority: &mut Sequencer<'_>,
        space_id: SpaceId,
        signer_key: &I::Key,
        request: &SpendRequest,
        event: QueuedEvent,
        now_ms: u64,
    ) -> Result<SpendResult, FenceError> {
        if request.space_id != space_id {
            return Err(FenceError::RequestMismatch);
        }
        if authority.durable().generation != request.generation {
            return Err(FenceError::GenerationChanged);
        }
        let labels = LabelStore::open(authority.store()).map_err(label_error)?;
        let did = I::did(signer_key);
        let mut receipt = SpendReceipt {
            space_id,
            generation: request.generation,
            position: 0,
            claim: request.claim,
            request_id: request.request_id,
            key: I::public_key(signer_key),
            signature: Vec::new(),
        };
        // Bind redeliveries to the admitted caller and every request field.
        let fingerprint: [u8; 32] = Sha256::new()
            .chain_update(receipt.payload(did))
            .chain_update(event.principal)
            .finalize()
            .into();
        let spent = labels.is_consumed(&request.claim);
        if let Some((stored, position)) = lookup(authority.store(), &request.request_id)? {
            if stored != fingerprint || !spent || position > authority.durable().batch {
                return Err(FenceError::RequestMismatch);
            }
            receipt.position = position;
        } else if spent {
            return Ok(SpendResult::AlreadySpent);
        } else {
            let position = authority.durable().batch + 1;
            receipt.position = position;
            let outcome = receipt.payload(did);
            let claim = request.claim;
            let options = BatchOptions {
                coarse_time_ms: i64::try_from(now_ms)
                    .map_err(|_| FenceError::InvalidSubmission)?
                    .max(authority.coarse_time_ms()),
                write_plane: Some(Box::new(|writer, records| {
                    if records != [PlaneRecord::ConsumedClaim { claim: claim.id }] {
                        return Err(binding::Error::Format("Missing consuming event"));
                    }
                    labels
                        .batch_writer(writer)
                        .and_then(|mut tx| tx.record_consumed_claim(claim))
                        .map_err(label_error)?;
                    writer.write_op(|db| {
                        db.batch(
                            "CREATE TABLE IF NOT EXISTS fence_spends (
                            request_id BLOB PRIMARY KEY, fingerprint BLOB NOT NULL,
                            position INTEGER NOT NULL) WITHOUT ROWID",
                        )?;
                        db.execute(
                            "INSERT INTO fence_spends VALUES (?, ?, ?)",
                            params![request.request_id, fingerprint, position],
                        )?;
                        Ok(())
                    })
                })),
                ..Default::default()
            };
            let report = authority.submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(outcome.clone()));
                    overlay
                        .plane_records
                        .push(PlaneRecord::ConsumedClaim { claim: claim.id });
                    Ok(overlay)
                },
                options,
            )?;
            if report.accepted != 1 || report.durable.batch != position {
                return Err(FenceError::InvalidSubmission);
            }
        }
        receipt.signature =
            I::sign(signer_key, &receipt.payload(did)).ok_or(FenceError::SigningFailed)?;
        Ok(SpendResult::Committed(receipt))
    }
}

fn lookup(store: &Store, request_id: &[u8; 32]) -> binding::Result<Option<([u8; 32], u64)>> {
    let db = store.db();
    if db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='fence_spends'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        return Ok(None);
    }
    Ok(db
        .query(
            "SELECT fingerprint, position FROM fence_spends WHERE request_id=?",
            [request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?
        .pop())
}

/// Sends a consuming event, then runs exactly one local invocation (XSPACE-35).
/// A local rollback leaves the remote outcome intact. The host supplies the
/// original admitted ingress on retry, including after a lost reply.
pub fn commit_with_spent_authority<I: FenceIdentity>(
    local: &mut Sequencer<'_>,
    space_id: SpaceId,
    generation: u64,
    claim: ConsumedClaim,
    authority_dids: &AuthorityDids,
    spend: impl FnOnce(&SpendRequest) -> Result<SpendResult, FenceError>,
    submission: Submission<'_>,
) -> Result<BatchReport, FenceError> {
    let [event] = submission.events.as_slice() else {
        return Err(FenceError::InvalidSubmission);
    };
    if !submission.options.remote_basis.is_empty() {
        return Err(FenceError::InvalidSubmission);
    }
    let did = authority_dids
        .get(&space_id)
        .ok_or(FenceError::UnknownAuthority)?;
    // The same proof must never authorize two local stores or two ingresses.
    let local_id = local.store().db().identity()?;
    let input = rmp_serde::to_vec(
        &event
            .clone()
            .into_logged(EventOutcome::Accepted(Vec::new())),
    )
    .map_err(|_| FenceError::InvalidSubmission)?;
    let request_id = Sha256::new()
        .chain_update(b"cf-row-fence/consumer/v1\0")
        .chain_update(local_id.instance_id)
        .chain_update(local_id.generation.to_be_bytes())
        .chain_update(input)
        .finalize()
        .into();
    let request = SpendRequest {
        space_id,
        generation,
        claim,
        request_id,
    };
    let SpendResult::Committed(receipt) = spend(&request)? else {
        return Err(FenceError::AlreadySpent);
    };
    let basis = receipt.verify::<I>(&request, did)?;
    commit(local, submission, vec![basis])
}
