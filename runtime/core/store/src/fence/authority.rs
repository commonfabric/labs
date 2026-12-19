//! Checks one authority snapshot and signs its confirmed position.

use std::marker::PhantomData;

use sha2::{Digest, Sha256};

use crate::{
    binding::{self, Snapshot, Store},
    events::PrincipalId,
    labels::{GrantId, LabelStore},
    log::{PlaneRecord, head_batch, meta, read_batch},
    members::Role,
    schema::RelationKey,
    sequencer::PlaneWriter,
    two_commit::SpaceId,
};

use super::{FenceIdentity, label_error, statement};

/// All dependencies read from one authority at a mirror's durable position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FenceDependency {
    pub space_id: SpaceId,
    pub expected_generation: u64,
    /// Space partition position published by the mirror.
    pub relied_position: u64,
    pub required_grants: Vec<GrantId>,
    pub required_members: Vec<(PrincipalId, Role)>,
    pub relied_rows: Vec<(RelationKey, [u8; 32], u64)>,
}

impl FenceDependency {
    /// Commits to the three lists in canonical order, retaining multiplicity.
    pub fn request_digest(&self) -> [u8; 32] {
        let mut digest = Sha256::new()
            .chain_update(b"cf-row-fence/request/v1\0")
            .chain_update(self.space_id)
            .chain_update(self.expected_generation.to_be_bytes())
            .chain_update(self.relied_position.to_be_bytes());
        let mut grants = self.required_grants.clone();
        let mut members = self.required_members.clone();
        let mut rows = self.relied_rows.clone();
        grants.sort_unstable();
        members.sort_unstable_by_key(|(id, role)| (id.0, *role));
        rows.sort_unstable();
        digest.update((grants.len() as u64).to_be_bytes());
        for grant in grants {
            digest.update(grant);
        }
        digest.update((members.len() as u64).to_be_bytes());
        for (id, role) in members {
            digest.update(id.0);
            digest.update([role as u8]);
        }
        digest.update((rows.len() as u64).to_be_bytes());
        for (relation, id, version) in rows {
            digest.update(relation.lineage.0);
            digest.update(relation.relation.0.to_be_bytes());
            digest.update(id);
            digest.update(version.to_be_bytes());
        }
        digest.finalize().into()
    }
}

/// An authority's statement about a specific dependency set (XSPACE-33).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FenceConfirmation {
    pub space_id: SpaceId,
    pub generation: u64,
    /// Durable batch number, including authority-only batches.
    pub confirmed_position: u64,
    /// Space partition high-water mark at that batch.
    pub space_position: u64,
    pub request_digest: [u8; 32],
    pub valid_until_ms: u64,
    /// The authority's public key. The signature does not cover it.
    pub key: Vec<u8>,
    /// The signature alone.
    pub signature: Vec<u8>,
}

impl FenceConfirmation {
    pub(super) fn payload(&self, did: &str) -> Vec<u8> {
        let mut bytes = statement(
            b"cf-row-fence/confirm/v2\0",
            did,
            self.space_id,
            self.generation,
            self.confirmed_position,
        );
        bytes.extend(self.space_position.to_be_bytes());
        bytes.extend(self.request_digest);
        bytes.extend(self.valid_until_ms.to_be_bytes());
        bytes
    }
}

/// An authority refuses a stale dependency or an unverifiable snapshot.
#[derive(Debug)]
pub enum FenceRefusal {
    WrongSpace,
    GenerationChanged,
    PositionBehind,
    Changed { at_position: u64 },
    InvalidWindow,
    Store(binding::Error),
    SigningFailed,
}

impl From<binding::Error> for FenceRefusal {
    fn from(error: binding::Error) -> Self {
        Self::Store(error)
    }
}

/// The source's single writer owns the live membership relation during this read.
pub struct AuthorityResponder<I>(PhantomData<I>);

impl<I: FenceIdentity> AuthorityResponder<I> {
    /// Confirms the entire request at one durable head. Grant deadlines cap
    /// the authority's window even when the requested lifetime is longer.
    pub fn confirm(
        store: &Store,
        space_id: SpaceId,
        signer_key: &I::Key,
        request: &FenceDependency,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Result<FenceConfirmation, FenceRefusal> {
        if request.space_id != space_id {
            return Err(FenceRefusal::WrongSpace);
        }
        let until = now_ms
            .checked_add(ttl_ms)
            .filter(|&v| v > now_ms)
            .ok_or(FenceRefusal::InvalidWindow)?;
        let (position, space_position, valid_until_ms) = store
            .reader()?
            .read(|snapshot| Ok(check_snapshot(store, snapshot, request, now_ms, until)))??;
        let mut confirmation = FenceConfirmation {
            space_id,
            generation: request.expected_generation,
            confirmed_position: position,
            space_position,
            request_digest: request.request_digest(),
            valid_until_ms,
            key: I::public_key(signer_key),
            signature: Vec::new(),
        };
        confirmation.signature = I::sign(signer_key, &confirmation.payload(I::did(signer_key)))
            .ok_or(FenceRefusal::SigningFailed)?;
        Ok(confirmation)
    }
}

fn check_snapshot(
    store: &Store,
    snapshot: &Snapshot<'_>,
    request: &FenceDependency,
    now_ms: u64,
    mut until: u64,
) -> Result<(u64, u64, u64), FenceRefusal> {
    let generation = snapshot.db().identity()?.generation;
    if generation != request.expected_generation {
        return Err(FenceRefusal::GenerationChanged);
    }
    let head = head_batch(snapshot.db())?;
    let space_position = meta(snapshot.db(), "space_position")?;
    if space_position < request.relied_position || head < space_position {
        return Err(FenceRefusal::PositionBehind);
    }
    let changed = || FenceRefusal::Changed { at_position: head };
    if !request.required_grants.is_empty() {
        let labels = LabelStore::load(snapshot).map_err(label_error)?;
        for id in &request.required_grants {
            let grant = labels.grant(id).ok_or_else(changed)?;
            if let Some(deadline) = grant.deadline {
                let deadline = deadline.millis();
                if now_ms >= deadline {
                    return Err(changed());
                }
                until = until.min(deadline);
            }
        }
    }
    for &(principal, required) in &request.required_members {
        let role = store
            .members()
            .entries(principal)?
            .and_then(|(own, everyone)| own.max(everyone));
        if role < Some(required) {
            return Err(changed());
        }
    }
    let mut check_moves = false;
    for &(relation, id, version) in &request.relied_rows {
        let row = snapshot.get(relation, &id)?.ok_or_else(changed)?;
        check_moves |= row.partition != 0;
        if let Some(expiry) = row.expiry {
            let deadline = expiry.millis();
            if deadline <= now_ms {
                return Err(changed());
            }
            until = until.min(deadline);
        }
        if u64::try_from(row.version).ok() != Some(version)
            || (row.partition == 0 && version > request.relied_position)
        {
            return Err(changed());
        }
    }
    // Row versions are partition-local. Moving a row can reuse its number.
    if check_moves {
        for batch in (1..=head).rev() {
            let record = read_batch(snapshot, generation, batch)?.ok_or_else(changed)?;
            if record.header.space_position <= request.relied_position {
                break;
            }
            if request.relied_rows.iter().any(|&(relation, id, _)| {
                record
                    .prior_rows
                    .binary_search_by_key(&(relation, id), |r| (r.relation, r.id))
                    .is_ok()
            }) {
                return Err(FenceRefusal::Changed { at_position: batch });
            }
        }
    }
    Ok((head, space_position, until))
}

/// Applies an authorized revocation batch at the same position as its log
/// record. The caller supplies the label snapshot of the active sequencer.
pub fn revocation_writer(labels: &LabelStore) -> PlaneWriter<'_> {
    Box::new(|writer, records| {
        let mut tx = labels.batch_writer(writer).map_err(label_error)?;
        for record in records {
            let PlaneRecord::Revocation { grant, .. } = record else {
                return Err(binding::Error::Format("Expected only grant revocations"));
            };
            tx.record_revocation(*grant).map_err(label_error)?;
        }
        Ok(())
    })
}
