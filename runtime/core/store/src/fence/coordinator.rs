//! Collects confirmations concurrently and commits a complete verified basis.

use std::{collections::BTreeMap, marker::PhantomData, thread};

use crate::{
    binding,
    log::{RemoteBasisEntry, read_batch},
    sequencer::{BatchHandler, BatchOptions, BatchReport, QueuedEvent, Sequencer},
};

use super::{
    AuthorityDids, FenceConfirmation, FenceDependency, FenceError, FenceIdentity, FenceRefusal,
};

/// Display reads rely on the mirror lease alone (XSPACE-36).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadMode {
    Display,
    FencedCommit,
}

/// Coordinates a single batch across its distinct remote authorities.
pub struct FenceCoordinator<I>(PhantomData<I>);

impl<I: FenceIdentity> FenceCoordinator<I> {
    /// Dispatches all requests before waiting for replies. The host supplies
    /// the peer transport and bounds the fan-out of the admitted batch.
    pub fn request(
        mode: ReadMode,
        dependencies: &[FenceDependency],
        send: impl Fn(&FenceDependency) -> Result<FenceConfirmation, FenceRefusal> + Sync,
    ) -> Result<Vec<FenceConfirmation>, FenceError> {
        if mode == ReadMode::Display {
            return Ok(Vec::new());
        }
        thread::scope(|scope| {
            let mut calls = Vec::with_capacity(dependencies.len());
            for dependency in dependencies {
                calls.push(
                    thread::Builder::new()
                        .spawn_scoped(scope, || send(dependency))
                        .map_err(|_| FenceError::DispatchFailed)?,
                );
            }
            // Join every peer, including those finishing after a refusal.
            let mut replies = Vec::with_capacity(calls.len());
            for call in calls {
                replies.push(
                    call.join()
                        .map_err(|_| FenceError::DispatchFailed)
                        .and_then(|reply| reply.map_err(FenceError::Refused)),
                );
            }
            replies.into_iter().collect()
        })
    }

    /// Verifies one proof per space against the host's trusted authority map.
    /// RULING-PENDING(XSPACE-34) A later revocation leaves the earlier
    /// confirmed position usable for the remainder of its signed window.
    pub fn verify_confirmations(
        dependencies: &[FenceDependency],
        confirmations: &[FenceConfirmation],
        authority_dids: &AuthorityDids,
        now_ms: u64,
    ) -> Result<Vec<RemoteBasisEntry>, FenceError> {
        let mut requests = BTreeMap::new();
        for dependency in dependencies {
            if requests.insert(dependency.space_id, dependency).is_some() {
                return Err(FenceError::DuplicateSpace);
            }
        }
        let mut basis = Vec::with_capacity(dependencies.len());
        for proof in confirmations {
            let request = requests
                .remove(&proof.space_id)
                .ok_or(FenceError::UnexpectedConfirmation)?;
            let did = authority_dids
                .get(&proof.space_id)
                .ok_or(FenceError::UnknownAuthority)?;
            if !I::verify(did, &proof.key, &proof.payload(did), &proof.signature) {
                return Err(FenceError::InvalidSignature);
            }
            if proof.generation != request.expected_generation {
                return Err(FenceError::GenerationChanged);
            }
            if proof.space_position < request.relied_position
                || proof.confirmed_position < proof.space_position
            {
                return Err(FenceError::PositionBehind);
            }
            if proof.request_digest != request.request_digest() {
                return Err(FenceError::RequestMismatch);
            }
            if now_ms >= proof.valid_until_ms {
                return Err(FenceError::Expired);
            }
            basis.push(RemoteBasisEntry {
                space_id: proof.space_id,
                generation: proof.generation,
                position: proof.confirmed_position,
            });
        }
        if !requests.is_empty() {
            return Err(FenceError::MissingConfirmation);
        }
        basis.sort_unstable_by_key(|entry| entry.space_id);
        Ok(basis)
    }
}

/// Admitted inputs and trusted hooks. The fence owns the entire remote basis.
pub struct Submission<'a> {
    pub events: Vec<QueuedEvent>,
    pub handler: &'a mut dyn BatchHandler,
    pub options: BatchOptions<'a>,
}

const WINDOW_CLOSED: &str = "Remote confirmation expired during the batch";

/// Rechecks the earliest expiry inside the batch transaction after handlers,
/// guards, derivation, and plane writes. The clock uses authority time in ms.
pub fn fenced_commit<'a, I: FenceIdentity>(
    local: &mut Sequencer<'_>,
    dependencies: &[FenceDependency],
    confirmations: &[FenceConfirmation],
    authority_dids: &AuthorityDids,
    now_ms: &'a dyn Fn() -> u64,
    mut submission: Submission<'a>,
) -> Result<BatchReport, FenceError> {
    let basis = FenceCoordinator::<I>::verify_confirmations(
        dependencies,
        confirmations,
        authority_dids,
        now_ms(),
    )?;
    let until = confirmations
        .iter()
        .map(|p| p.valid_until_ms)
        .min()
        .ok_or(FenceError::MissingConfirmation)?;
    let write = submission.options.write_plane.take();
    submission.options.write_plane = Some(Box::new(move |writer, records| {
        if let Some(write) = write {
            write(writer, records)?;
        } else if !records.is_empty() {
            return Err(binding::Error::Format("Missing atomic plane writer"));
        }
        if now_ms() >= until {
            return Err(binding::Error::Format(WINDOW_CLOSED));
        }
        Ok(())
    }));
    commit(local, submission, basis).map_err(|error| match error {
        FenceError::Store(binding::Error::Format(WINDOW_CLOSED)) => FenceError::Expired,
        other => other,
    })
}

/// Submits through the owning sequencer and checks the exact synced record.
pub(super) fn commit(
    local: &mut Sequencer<'_>,
    mut submission: Submission<'_>,
    basis: Vec<RemoteBasisEntry>,
) -> Result<BatchReport, FenceError> {
    if submission.events.is_empty() || !submission.options.remote_basis.is_empty() {
        return Err(FenceError::InvalidSubmission);
    }
    submission.options.remote_basis.clone_from(&basis);
    let report = local.submit(submission.events, submission.handler, submission.options)?;
    let batch = report.durable.batch;
    let readback = || {
        local.store().reader()?.read(|snapshot| {
            let record = read_batch(snapshot, report.durable.generation, batch)?;
            if !record.is_some_and(|r| r.remote_basis == basis) {
                return Err(binding::Error::Format(
                    "Durable remote basis differs from the verified basis",
                ));
            }
            Ok(())
        })
    };
    readback().map_err(|error| FenceError::Readback { batch, error })?;
    Ok(report)
}
