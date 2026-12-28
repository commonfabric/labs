#![forbid(unsafe_code)]

//! Assigns durable ingress identifiers and resolves retries for a space.

mod ingress;
mod rows;

use std::{
    collections::{HashMap, hash_map::Entry},
    num::NonZeroU64,
    sync::{Arc, Mutex},
};

use rusqlite::types::ValueRef;

use crate::{
    binding::{Reader, Result, Store, Work, Writer},
    log::LoggedArgument,
    sequencer::QueuedEvent,
};

pub(crate) use self::ingress::reserve_one;
pub use self::ingress::{IngressBlock, IngressReservations, reserved_bound};
pub(crate) use self::rows::find_retry;
use self::rows::record_committed;
pub use self::rows::{complete_internal, enqueue_internal, pending_internal};

impl Reader {
    /// Checks a CLIENT-116 predecessor without materializing its outcome.
    pub fn predecessor_settled(
        &self,
        actor: PrincipalId,
        target: EventTarget,
        prior: &[u8],
    ) -> Result<bool> {
        self.query_metadata(|db| Ok(!db.query(
            "SELECT 1 FROM events WHERE principal=? AND target=? AND retry_key=? AND outcome IS NOT NULL",
            rusqlite::params![actor.0, target.encode(), prior],
            |_| Ok(()),
        )?.is_empty()))
    }
}

/// A space-local event identifier, in admission order.
pub type IngressId = u64;

/// A space-local batch identifier.
pub type BatchId = u64;

pub use crate::schema::admin::{EventTarget, PrincipalId};

/// Admission limits for the space's active sequencer.
#[derive(Clone, Copy, Debug)]
pub struct AdmissionConfig {
    /// Number of ingress identifiers reserved per synced space transaction.
    pub block_size: NonZeroU64,

    /// Maximum age of a client event, inclusive, in milliseconds.
    pub retry_window_ms: u64,
}

impl Default for AdmissionConfig {
    fn default() -> Self {
        Self {
            block_size: NonZeroU64::new(1024).unwrap(),
            retry_window_ms: 24 * 60 * 60 * 1000,
        }
    }
}

/// A fresh external action awaiting execution by the sequencer.
#[derive(Debug)]
pub struct AdmittedEvent {
    ingress: IngressId,
    principal: PrincipalId,
    target: EventTarget,
    pub(crate) retry_key: Option<Vec<u8>>,
}

impl AdmittedEvent {
    /// Returns the identity assigned before this event runs.
    pub fn ingress(&self) -> IngressId {
        self.ingress
    }

    /// Returns the acting principal assigned at admission.
    pub fn principal(&self) -> PrincipalId {
        self.principal
    }

    /// Returns the invocation site to execute.
    pub fn target(&self) -> EventTarget {
        self.target
    }

    /// The size this event would count against the batch bound once queued
    /// with these inputs.
    pub fn queued_len(&self, arguments: &[LoggedArgument], evidence: Option<&[u8]>) -> usize {
        self.queued_len_with_retry_key(arguments, evidence, self.retry_key.as_deref())
    }

    /// Measures a replay that will be admitted under a separate retry key.
    pub fn queued_len_with_retry_key(
        &self,
        arguments: &[LoggedArgument],
        evidence: Option<&[u8]>,
        retry_key: Option<&[u8]>,
    ) -> usize {
        crate::sequencer::queued_len(self.target.encode().len(), retry_key, evidence, arguments)
    }

    /// Adds the handler inputs to this event's admitted identity.
    pub fn queue(
        &self,
        plan_hash: [u8; 32],
        arguments: Vec<LoggedArgument>,
        evidence: Option<Vec<u8>>,
        admitted_at_ms: i64,
        random_seed: [u8; 32],
    ) -> QueuedEvent {
        QueuedEvent {
            ingress: self.ingress,
            principal: self.principal.0,
            target: self.target.encode(),
            retry_key: self.retry_key.clone(),
            plan_hash,
            arguments,
            evidence,
            admitted_at_ms,
            random_seed,
            provenance: None,
        }
    }
}

/// The result of submitting an external event.
#[derive(Debug)]
pub enum Admission {
    /// A fresh action for the sequencer to execute.
    New(AdmittedEvent),

    /// A duplicate of an action awaiting a durable outcome.
    InFlight { ingress: IngressId },

    /// The durable result of a previously executed action.
    Redelivery {
        ingress: IngressId,
        outcome: Vec<u8>,
    },

    /// An event rejected before allocation or lookup.
    Refused(AdmissionRefusal),
}

/// A rejection made before the event enters the sequencer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionRefusal {
    /// The event is older than the permitted retry window.
    OutsideRetryWindow,
}

/// An internal event assigned an ingress ID before its causing transaction.
#[derive(Debug, Eq, PartialEq)]
pub struct InternalEvent {
    ingress: IngressId,
    principal: PrincipalId,
    target: EventTarget,
}

impl InternalEvent {
    /// Returns the identity used when the event runs in a later batch.
    pub fn ingress(&self) -> IngressId {
        self.ingress
    }

    /// Returns the principal under which the event runs.
    pub fn principal(&self) -> PrincipalId {
        self.principal
    }

    /// Returns the invocation site to execute.
    pub fn target(&self) -> EventTarget {
        self.target
    }
}

/// An internal event recovered from a read snapshot of the durable queue.
#[derive(Debug, Eq, PartialEq)]
pub struct PendingInternal {
    pub event: InternalEvent,
    pub causing_batch: Option<BatchId>,
}

/// A sequenced external event and the outcome to persist in its batch.
pub struct EventOutcome<'a> {
    pub event: &'a AdmittedEvent,
    pub outcome: &'a [u8],
}

#[derive(Eq, Hash, PartialEq)]
struct RetryScope {
    principal: PrincipalId,
    target: EventTarget,
    key: Vec<u8>,
}

enum RetryState {
    Unrecorded,
    InFlight(IngressId),
    Committed {
        ingress: IngressId,
        outcome: Vec<u8>,
    },
}

/// The active sequencer's event state. The host holds the space's exclusive
/// writer lock for its lifetime and submits events and outcomes for this space.
pub struct EventAdmission<'journal> {
    store: Store,
    ingress: IngressReservations<'journal>,
    retries: RetryCache,
}

impl<'journal> EventAdmission<'journal> {
    /// Opens admission with the latest durable restore-journal bound and a hook
    /// that must append and sync each new bound before returning `Ok(())`.
    /// An empty journal has bound zero.
    pub fn open(
        mut store: Store,
        config: AdmissionConfig,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> Result<()> + Send + 'journal,
    ) -> Result<Self> {
        let ingress =
            IngressReservations::open(&mut store, config.block_size, journal_bound, journal)?;
        Ok(Self {
            retries: RetryCache::new(config, &store),
            store,
            ingress,
        })
    }

    /// Gives access to the space's readers and binding work counters.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Reserves ingress capacity before the host starts accepting events.
    pub fn reserve_ingress_block(&mut self) -> Result<()> {
        self.ingress.reserve_if_empty(&mut self.store)
    }

    /// Releases the in-flight key after the host declines or commits the event.
    pub fn release(&mut self, event: &AdmittedEvent) {
        self.retries.release(event);
    }

    /// Evicts cached lookups while preserving the identities of queued events.
    pub fn clear_completed_retries(&mut self) {
        self.retries.clear_completed();
    }

    pub(crate) fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    /// Ends admission and returns the store to the host for parking or setup.
    pub fn into_store(self) -> Store {
        self.store
    }

    /// Checks the client time only for refusal. A keyed action in flight keeps
    /// its original ingress ID while the sequencer writes its outcome.
    pub fn admit(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
        retry_key: Option<Vec<u8>>,
        client_created_at_ms: i64,
        now_ms: i64,
    ) -> Result<Admission> {
        let decision = self.retries.admit(
            (principal, target),
            retry_key,
            (client_created_at_ms, now_ms),
            &mut (&mut self.store, &mut self.ingress),
            |(store, _), scope| find_retry(store.db(), scope.principal, scope.target, &scope.key),
            |(store, ingress)| ingress.allocate(store).map(Some),
        )?;
        Ok(decision.expect("writer allocates ingress on demand"))
    }

    /// Assigns an ingress ID before opening the transaction that enqueues it.
    pub fn reserve_internal(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
    ) -> Result<InternalEvent> {
        Ok(InternalEvent {
            ingress: self.ingress.allocate(&mut self.store)?,
            principal,
            target,
        })
    }

    /// Runs a sequencing turn and evicts its retry scopes once durable.
    pub(crate) fn commit_queued<T>(
        &mut self,
        events: Vec<QueuedEvent>,
        commit: impl FnOnce(&mut Store, Vec<QueuedEvent>) -> Result<T>,
    ) -> Result<T> {
        let mut retries = Vec::new();
        for event in &events {
            if let Some(key) = &event.retry_key {
                retries.push(RetryScope {
                    principal: PrincipalId(event.principal),
                    target: EventTarget::decode(ValueRef::Blob(&event.target))?,
                    key: key.clone(),
                });
            }
        }
        let result = commit(&mut self.store, events)?;
        for retry in retries {
            self.retries.entries.remove(&retry);
        }
        Ok(result)
    }

    /// Writes the batch and its external outcomes in the same synced
    /// transaction and publishes them to the retry cache before returning.
    /// After a failed batch, reopen the space per STORE-28.
    pub fn write_batch<T>(
        &mut self,
        batch: BatchId,
        outcomes: &[EventOutcome<'_>],
        write: impl FnOnce(&Writer<'_>) -> Result<T>,
    ) -> Result<T> {
        let ids = || outcomes.iter().map(|item| item.event.ingress);
        let through = self.retries.limits.latest(ids());
        let value = self.store.write(|writer| {
            let value = write(writer)?;
            for completed in outcomes {
                record_committed(writer, completed.event, batch, completed.outcome)?;
            }
            if let Some(through) = through {
                record_limit(writer, batch, through)?;
            }
            Ok(value)
        })?;
        self.retries.limits.release(ids());
        for completed in outcomes {
            let event = completed.event;
            if let Some(key) = &event.retry_key {
                let scope = RetryScope {
                    principal: event.principal,
                    target: event.target,
                    key: key.clone(),
                };
                self.retries.entries.insert(
                    scope,
                    RetryState::Committed {
                        ingress: event.ingress,
                        outcome: completed.outcome.to_vec(),
                    },
                );
            }
        }
        Ok(value)
    }
}

/// Admits events from a reserved block while the space's writer sequences turns.
/// A host uses one admission queue and supplies blocks from its space's writer.
pub struct ReadAdmission {
    reader: Reader,
    ingress: IngressBlock,
    retries: RetryCache,
}

impl ReadAdmission {
    /// Opens a read-only retry lookup against the space that reserved the block.
    pub fn open(store: &Store, config: AdmissionConfig, ingress: IngressBlock) -> Result<Self> {
        Ok(Self {
            reader: store.reader()?,
            ingress,
            retries: RetryCache::new(config, store),
        })
    }

    /// Resolves retries before consuming a reserved ID. Returns `None` when
    /// an unrecorded event needs a new block from the writer.
    pub fn admit(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
        retry_key: Option<Vec<u8>>,
        client_created_at_ms: i64,
        now_ms: i64,
    ) -> Result<Option<Admission>> {
        self.retries.admit(
            (principal, target),
            retry_key,
            (client_created_at_ms, now_ms),
            &mut (&self.reader, &mut self.ingress),
            |(reader, _), scope| {
                reader
                    .query_metadata(|db| find_retry(db, scope.principal, scope.target, &scope.key))
            },
            |(_, ingress)| Ok(ingress.allocate()),
        )
    }

    /// Assigns an ID to an event that a later transaction enqueues. Returns
    /// `None` when a new block from the writer is needed.
    pub fn reserve_internal(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
    ) -> Option<InternalEvent> {
        Some(InternalEvent {
            ingress: self.ingress.allocate()?,
            principal,
            target,
        })
    }

    /// Counts the consecutive IDs available without another reservation.
    pub fn remaining_ingress(&self) -> IngressId {
        self.ingress.remaining()
    }

    /// Reports when fresh events need another durable reservation.
    pub fn needs_ingress(&self) -> bool {
        self.ingress.is_empty()
    }

    /// Transfers the unallocated suffix to another admission under the same
    /// exclusive writer turn. This reader needs a fresh block before admitting.
    pub fn take_ingress(&mut self) -> IngressBlock {
        std::mem::take(&mut self.ingress)
    }

    /// Installs the next block after the previous one has been exhausted.
    pub fn supply_ingress(&mut self, ingress: IngressBlock) {
        assert!(self.needs_ingress());
        self.ingress = ingress;
    }

    /// Releases the in-flight key after the host declines or commits the event.
    pub fn release(&mut self, event: &AdmittedEvent) {
        self.retries.release(event);
    }

    /// Evicts cached lookups while preserving the identities of queued events.
    pub fn clear_completed_retries(&mut self) {
        self.retries.clear_completed();
    }

    /// Returns the upper bound of the block this admission was last supplied.
    /// A host that shares the space's writer compares it with
    /// [`reserved_bound`] to learn that another admission reserved since.
    pub fn ingress_bound(&self) -> IngressId {
        self.ingress.bound()
    }

    /// Forgets every cached lookup, as a newly opened admission does, and
    /// keeps the reserved block. For a host that settles each event before
    /// it admits the next, so no admitted event is still queued.
    pub fn forget_retries(&mut self) {
        self.retries
            .limits
            .release(
                self.retries
                    .entries
                    .values()
                    .filter_map(|state| match state {
                        RetryState::InFlight(id) => Some(*id),
                        _ => None,
                    }),
            );
        self.retries.entries.clear();
    }

    /// Returns work observed on the retry reader and resets its counters.
    pub fn take_work(&self) -> Work {
        self.reader.take_work()
    }
}

/// Carries the inclusive refusal boundary from either admission queue to
/// the writer. A client clock can be ahead of the recorded admission time.
#[derive(Clone, Default)]
pub(crate) struct RetryLimits(Arc<Mutex<HashMap<IngressId, i64>>>);

impl RetryLimits {
    pub(crate) fn latest(&self, ids: impl Iterator<Item = IngressId>) -> Option<i64> {
        let limits = self.0.lock().expect("retry limits");
        ids.filter_map(|id| limits.get(&id).copied()).max()
    }

    pub(crate) fn release(&self, ids: impl Iterator<Item = IngressId>) {
        let mut limits = self.0.lock().expect("retry limits");
        for id in ids {
            limits.remove(&id);
        }
    }
}

pub(crate) fn record_limit(writer: &Writer<'_>, batch: u64, through: i64) -> Result<()> {
    writer.write_op(|db| {
        db.execute("INSERT INTO retry_limits (batch, through_ms) VALUES (?, ?)
                    ON CONFLICT(batch) DO UPDATE SET through_ms = max(through_ms, excluded.through_ms)",
            rusqlite::params![i64::from_le_bytes(batch.to_le_bytes()), through])?;
        Ok(())
    })
}

/// Retry state shared by read-only admission and admission that owns the writer.
struct RetryCache {
    limits: RetryLimits,
    retry_window_ms: u64,
    entries: HashMap<RetryScope, RetryState>,
}

impl RetryCache {
    fn new(config: AdmissionConfig, store: &Store) -> Self {
        Self {
            limits: store.retry_limits.clone(),
            retry_window_ms: config.retry_window_ms,
            entries: HashMap::new(),
        }
    }

    fn admit<C>(
        &mut self,
        (principal, target): (PrincipalId, EventTarget),
        retry_key: Option<Vec<u8>>,
        (created, now): (i64, i64),
        context: &mut C,
        find: impl FnOnce(&mut C, &RetryScope) -> Result<Option<(IngressId, Vec<u8>)>>,
        allocate: impl FnOnce(&mut C) -> Result<Option<IngressId>>,
    ) -> Result<Option<Admission>> {
        if i128::from(now) - i128::from(created) > i128::from(self.retry_window_ms) {
            return Ok(Some(Admission::Refused(
                AdmissionRefusal::OutsideRetryWindow,
            )));
        }

        let ingress = if let Some(key) = &retry_key {
            let scope = RetryScope {
                principal,
                target,
                key: key.clone(),
            };
            let state = match self.entries.entry(scope) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let state = find(context, entry.key())?
                        .map_or(RetryState::Unrecorded, |(ingress, outcome)| {
                            RetryState::Committed { ingress, outcome }
                        });
                    entry.insert(state)
                }
            };
            match state {
                RetryState::InFlight(ingress) => {
                    return Ok(Some(Admission::InFlight { ingress: *ingress }));
                }
                RetryState::Committed { ingress, outcome } => {
                    return Ok(Some(Admission::Redelivery {
                        ingress: *ingress,
                        outcome: outcome.clone(),
                    }));
                }
                RetryState::Unrecorded => {
                    let Some(ingress) = allocate(context)? else {
                        return Ok(None);
                    };
                    self.limits.0.lock().expect("retry limits").insert(
                        ingress,
                        created.saturating_add_unsigned(self.retry_window_ms),
                    );
                    *state = RetryState::InFlight(ingress);
                    ingress
                }
            }
        } else {
            let Some(ingress) = allocate(context)? else {
                return Ok(None);
            };
            ingress
        };
        Ok(Some(Admission::New(AdmittedEvent {
            ingress,
            principal,
            target,
            retry_key,
        })))
    }

    fn release(&mut self, event: &AdmittedEvent) {
        if let Some(key) = &event.retry_key {
            let scope = RetryScope {
                principal: event.principal,
                target: event.target,
                key: key.clone(),
            };
            if matches!(self.entries.get(&scope), Some(RetryState::InFlight(id)) if *id == event.ingress)
            {
                self.entries.remove(&scope);
                self.limits.release(std::iter::once(event.ingress));
            }
        }
    }

    fn clear_completed(&mut self) {
        self.entries
            .retain(|_, state| matches!(state, RetryState::InFlight(_)));
    }
}

pub use crate::schema::outcome::Outcome;
