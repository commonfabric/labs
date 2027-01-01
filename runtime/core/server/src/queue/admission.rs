//! Prepares authenticated events and resolves their retry identities.

use std::{
    num::NonZeroU64,
    time::{SystemTime, UNIX_EPOCH},
};

use commonfabric_core_store::{
    events::{Admission, AdmittedEvent, EventTarget, IngressId, ReadAdmission},
    log::LoggedArgument,
    sequencer::QueuedEvent,
};

use crate::{
    HostResult,
    protocol::{
        EventMessage, EventOutcome, FrameMessage, Identifier, Outcome, ReasonClass, ServerMessage,
    },
    session::{ActingSession, Session},
};

const MAX_CACHED_ADMISSIONS: usize = 4_096;

/// The adapter's canonical sequencer arguments and execution fuel bound.
pub struct EventInput {
    pub plan_hash: [u8; 32],
    pub arguments: Vec<LoggedArgument>,
    pub fuel: NonZeroU64,
}

/// Prepares the inputs from state shared with admission and the execution core.
pub type EventPreparer =
    Box<dyn Fn(ActingSession, &EventMessage) -> Result<EventInput, ReasonClass> + Send>;

/// Says whether the events after this one have to wait for its commit.
pub type BatchEnd = Box<dyn Fn(&EventMessage) -> bool + Send>;

/// A fresh event with the session identity and sequencer-assigned inputs.
pub struct AdmittedRequest {
    pub(crate) scan: Option<Box<commonfabric_core_store::sequencer::RuleFiring>>,
    pub(crate) rule: Option<commonfabric_core_ir::plan::RuleId>,
    pub session: ActingSession,
    pub message: EventMessage,
    pub target: EventTarget,
    pub(super) entry: AdmittedEvent,
    pub(super) queued: QueuedEvent,
    pub(crate) signer: Option<Box<commonfabric_core_identity::PublicKey>>,
    pub(crate) signature: Option<commonfabric_core_store::log::LoggedSignature>,
    pub(super) byte_len: usize,
    fuel: NonZeroU64,
}

impl AdmittedRequest {
    pub(super) fn new(
        session: ActingSession,
        message: EventMessage,
        entry: AdmittedEvent,
        admitted_at_ms: i64,
        input: EventInput,
    ) -> HostResult<Self> {
        let target = entry.target();
        let mut random_seed = [0; 32];
        getrandom::fill(&mut random_seed)?;
        let queued = QueuedEvent {
            ingress: entry.ingress(),
            principal: entry.principal().0,
            target: target.encode(),
            retry_key: Some(message.client_event_id.clone()),
            plan_hash: input.plan_hash,
            arguments: input.arguments,
            evidence: message.evidence.clone(),
            admitted_at_ms,
            random_seed,
            provenance: None,
        };
        Ok(Self {
            rule: None,
            scan: None,
            signer: None,
            signature: None,
            session,
            message,
            target,
            entry,
            byte_len: queued.byte_len(),
            queued,
            fuel: input.fuel,
        })
    }

    /// Returns the sequencer input measured at admission.
    pub fn queued(&self) -> QueuedEvent {
        self.queued.clone()
    }

    /// Returns the ingress order assigned by admission.
    pub fn ingress(&self) -> IngressId {
        self.queued.ingress
    }

    /// Returns the coarse time assigned at admission.
    pub fn admitted_at_ms(&self) -> i64 {
        self.queued.admitted_at_ms
    }

    /// Returns the maximum fuel the adapter may spend on this event.
    pub fn fuel(&self) -> u64 {
        self.fuel.get()
    }

    pub(super) fn byte_len(&self) -> usize {
        self.byte_len
    }
}

pub(super) type Redeliver = fn(ActingSession, &EventMessage, &[u8]) -> HostResult<Outcome>;

pub(super) struct AdmissionState {
    pub events: ReadAdmission,
    pub prepare: EventPreparer,
    pub ends_batch: BatchEnd,
    pub redeliver: Redeliver,
    pub last_time: i64,
    pub lookups: usize,
}

impl AdmissionState {
    pub(super) fn now(&self) -> HostResult<i64> {
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let now = i64::try_from(elapsed.as_secs())?.saturating_mul(1_000);
        Ok(now.max(self.last_time))
    }

    pub fn admit(
        &mut self,
        session: ActingSession,
        event: &EventMessage,
        target: EventTarget,
    ) -> HostResult<(Option<Admission>, i64)> {
        let now = self.now()?;
        if self.lookups >= MAX_CACHED_ADMISSIONS {
            self.events.clear_completed_retries();
            self.lookups = 0;
        }
        self.lookups += 1;
        let decision = self.events.admit(
            session.principal,
            target,
            Some(event.client_event_id.clone()),
            event.created_at_ms.floor() as i64,
            now,
        )?;
        Ok((decision, now))
    }
}

/// Resolves the wire invocation site to its canonical retry scope.
pub(crate) fn event_target(event: &EventMessage) -> Option<EventTarget> {
    let owning_row = match &event.owning_row {
        Some(bytes) if bytes.len() == 32 => Some(bytes.as_slice().try_into().ok()?),
        Some(bytes) => {
            use commonfabric_core_ir::identity::{
                Cause, Derivation, IdentityKey, SpaceIdentity, mint,
            };
            let cause = commonfabric_core_abi::Core::allocation_cause(bytes)?;
            if !event.dependencies.contains(&cause.event) {
                return None;
            }
            // Retry scope must be stable before the creating event has run.
            // The execution binding resolves the actual owner from its receipt.
            let identity = SpaceIdentity::new(event.instance.as_slice().try_into().ok()?);
            Some(
                *mint(
                    &identity,
                    &Cause::Derived {
                        site: cause.creation.site,
                        from: Derivation::Group(IdentityKey::Bytes(bytes)),
                    },
                )
                .as_bytes(),
            )
        }
        None => None,
    };
    Some(EventTarget {
        instance: event.instance.as_slice().try_into().ok()?,
        handler: event.handler,
        owning_row,
    })
}

/// Sends a single admission outcome without advancing any view position.
pub(super) fn send_outcome(session: &Session, client_event_id: Identifier, kind: Outcome) {
    session.send(ServerMessage::Frame(FrameMessage {
        outcomes: vec![EventOutcome {
            client_event_id,
            kind,
        }],
        ..FrameMessage::default()
    }));
}
