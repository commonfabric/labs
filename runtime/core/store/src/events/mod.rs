#![forbid(unsafe_code)]

//! Assigns durable ingress identifiers and resolves retries for a space.

mod ingress;
mod rows;

use std::{
    collections::{HashMap, hash_map::Entry},
    num::NonZeroU64,
};

use crate::binding::{Result, Store, Writer};

use self::ingress::{Ingress, RestoreJournal};
use self::rows::find_retry;
pub use self::rows::{complete_internal, enqueue_internal, pending_internal, record_committed};

/// A space-local event identifier, in admission order.
pub type IngressId = u64;

/// A space-local batch identifier.
pub type BatchId = u64;

/// The acting principal assigned by the server from the client's session.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PrincipalId(pub [u8; 32]);

/// The invocation site, including the owner of a sub-pattern's state.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct EventTarget {
    pub instance: [u8; 32],
    pub verb: u32,
    pub owning_row: Option<[u8; 32]>,
}

/// Admission limits for the space's active sequencer.
#[derive(Clone, Copy, Debug)]
pub struct AdmissionConfig {
    /// Number of ingress identifiers reserved per synced space transaction.
    pub block_size: NonZeroU64,

    /// Maximum age of a client event, inclusive, in milliseconds.
    pub retry_window_ms: u64,

    /// Maximum time a client clock may be ahead, inclusive, in milliseconds.
    pub future_clock_skew_ms: u64,
}

impl Default for AdmissionConfig {
    fn default() -> Self {
        Self {
            block_size: NonZeroU64::new(1024).unwrap(),
            retry_window_ms: 24 * 60 * 60 * 1000,
            future_clock_skew_ms: 5 * 60 * 1000,
        }
    }
}

/// A fresh external action awaiting execution by the sequencer.
#[derive(Debug)]
pub struct AdmittedEvent {
    ingress: IngressId,
    principal: PrincipalId,
    target: EventTarget,
    retry_key: Option<Vec<u8>>,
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
    /// The timestamp falls outside the permitted age or future clock skew.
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
    ingress: Ingress<'journal>,
    config: AdmissionConfig,
    retries: HashMap<RetryScope, RetryState>,
}

impl<'journal> EventAdmission<'journal> {
    /// Opens admission on a store and resumes above its last reserved bound.
    pub fn open(store: Store, config: AdmissionConfig) -> Result<Self> {
        Self::load(store, config, None)
    }

    /// Opens admission with the latest durable restore-journal bound and a hook
    /// that appends and syncs new bounds. An empty journal has bound zero.
    pub fn open_with_restore_journal(
        store: Store,
        config: AdmissionConfig,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> Result<()> + 'journal,
    ) -> Result<Self> {
        Self::load(
            store,
            config,
            Some(RestoreJournal {
                bound: journal_bound,
                append: Box::new(journal),
            }),
        )
    }

    fn load(
        mut store: Store,
        config: AdmissionConfig,
        journal: Option<RestoreJournal<'journal>>,
    ) -> Result<Self> {
        let ingress = Ingress::load(&mut store, config.block_size, journal)?;
        Ok(Self {
            store,
            ingress,
            config,
            retries: HashMap::new(),
        })
    }

    /// Gives access to the space's readers and binding work counters.
    pub fn store(&self) -> &Store {
        &self.store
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
        let age = i128::from(now_ms) - i128::from(client_created_at_ms);
        if age > i128::from(self.config.retry_window_ms)
            || age < -i128::from(self.config.future_clock_skew_ms)
        {
            return Ok(Admission::Refused(AdmissionRefusal::OutsideRetryWindow));
        }

        let ingress = if let Some(key) = &retry_key {
            let scope = RetryScope {
                principal,
                target,
                key: key.clone(),
            };
            let state = match self.retries.entry(scope) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let state = find_retry(&self.store, principal, target, key)?
                        .map_or(RetryState::Unrecorded, |(ingress, outcome)| {
                            RetryState::Committed { ingress, outcome }
                        });
                    entry.insert(state)
                }
            };
            match state {
                RetryState::InFlight(ingress) => {
                    return Ok(Admission::InFlight { ingress: *ingress });
                }
                RetryState::Committed { ingress, outcome } => {
                    return Ok(Admission::Redelivery {
                        ingress: *ingress,
                        outcome: outcome.clone(),
                    });
                }
                RetryState::Unrecorded => {
                    let ingress = self.ingress.allocate(&mut self.store)?;
                    *state = RetryState::InFlight(ingress);
                    ingress
                }
            }
        } else {
            self.ingress.allocate(&mut self.store)?
        };
        Ok(Admission::New(AdmittedEvent {
            ingress,
            principal,
            target,
            retry_key,
        }))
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

    /// Writes the batch and its external outcomes in the same synced
    /// transaction. After a failed batch, reopen the space per STORE-28.
    pub fn write_batch<'batch, T>(
        &'batch mut self,
        batch: BatchId,
        outcomes: &'batch [EventOutcome<'batch>],
        write: impl FnOnce(&Writer<'_>) -> Result<T>,
    ) -> Result<CommittedBatch<'batch, T>> {
        let value = self.store.write(|writer| {
            let value = write(writer)?;
            for completed in outcomes {
                record_committed(writer, completed.event, batch, completed.outcome)?;
            }
            Ok(value)
        })?;
        Ok(CommittedBatch {
            value,
            retries: &mut self.retries,
            outcomes,
        })
    }
}

/// Proof that the binding synced a batch. Confirmation publishes its outcomes
/// to this space's retry cache before the sequencer releases the batch.
#[must_use = "Confirm the committed batch before resuming admission"]
pub struct CommittedBatch<'batch, T> {
    value: T,
    retries: &'batch mut HashMap<RetryScope, RetryState>,
    outcomes: &'batch [EventOutcome<'batch>],
}

impl<T> CommittedBatch<'_, T> {
    /// Publishes the durable outcomes to retries and returns the batch result.
    pub fn confirm_batch_committed(self) -> T {
        for completed in self.outcomes {
            let event = completed.event;
            if let Some(key) = &event.retry_key {
                let scope = RetryScope {
                    principal: event.principal,
                    target: event.target,
                    key: key.clone(),
                };
                self.retries.insert(
                    scope,
                    RetryState::Committed {
                        ingress: event.ingress,
                        outcome: completed.outcome.to_vec(),
                    },
                );
            }
        }
        self.value
    }
}
