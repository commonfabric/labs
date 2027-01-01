//! Checks effect overlays and turns sink outcomes into labeled internal events.

pub mod derived;
pub mod dialog;
pub mod native;
pub use derived::{DerivedRequestKey, DerivedRequests, DerivedState};

use std::{cell::RefCell, collections::BTreeMap};

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity, mint};
pub use commonfabric_core_kernel::Recipient;
use commonfabric_core_kernel::{
    Access, Atom, Clearance, IntegrityAtom, Label, TimedLabel, make_principal,
};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Error, Result, Store},
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    log::RefusalReason,
    outbox::{Binding, Outbox, Request, bind},
    schema::outcome::{Reason, ReasonClass},
    sequencer::{
        BatchOptions, BatchReport, EventOverlay, OutboxEntry, OverlayView, QueuedEvent, Sequencer,
    },
};

use crate::{
    cfc::reader_fact,
    roles::{Role, SpaceMembers, SpaceRoles, role},
};

pub use commonfabric_core_store::outbox::{
    Failure, OutboxResponse, RequestId, ResponseEvent, SinkId, State,
};

/// An installed service. Its name, kind and response headers determine its ID.
#[derive(Clone, Debug)]
pub struct SinkSpec {
    pub sink_id: SinkId,

    /// What an answer of the service carries as evidence.
    pub integrity: Vec<IntegrityAtom>,
    pub repeatable: bool,
    pub idempotent: bool,
    pub max_retries: u32,

    /// How many requests of one person the service gets in a second.
    pub max_requests: u32,

    /// Maximum size of the encoded response. Chunks that only preview it have
    /// the same limit of their own.
    pub max_response_bytes: usize,
    pub recipient: Recipient,
}

impl SinkSpec {
    /// Whether a request may leave a space with these `roles`. Data without
    /// declared readers has no label that names the readers of its space. So a
    /// service whose recipient is everyone takes requests only from a space that
    /// everybody may read.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/166
    pub fn serves(&self, roles: &SpaceRoles) -> bool {
        self.recipient != Recipient::Everyone || roles.everyone_reads()
    }
}

/// What is known of a person whose access decides what a request can carry.
/// A page asks with the same facts, so it shows no request as pending that is
/// refused later.
pub fn sender_facts(space: Option<[u8; 32]>, roles: &SpaceRoles, person: PrincipalId) -> Vec<Atom> {
    let name = MlDsa65Did::from_digest(person.0).to_string();
    let reader = space.and_then(|space| reader_fact(space, &name, role(person, roles)));
    [Atom::User(name)].into_iter().chain(reader).collect()
}

/// Whether somebody may send a request, and what it may carry.
struct Senders<'a> {
    sinks: &'a BTreeMap<SinkId, SinkSpec>,
    space: Option<[u8; 32]>,
    roles: SpaceRoles,
    labels: LabelStore,
}

impl<'a> Senders<'a> {
    fn new(sinks: &'a BTreeMap<SinkId, SinkSpec>, store: &Store) -> Result<Self> {
        Ok(Self {
            sinks,
            space: store.space_genesis()?.map(|genesis| genesis.space_id),
            roles: SpaceRoles::new(store.members()),
            labels: current_labels(store)?,
        })
    }

    /// Finds a service that takes requests from the space.
    fn sink(&self, id: &SinkId) -> Option<&'a SinkSpec> {
        let sink = self.sinks.get(id)?;
        (sink.sink_id == *id && sink.serves(&self.roles)).then_some(sink)
    }

    fn admits(&self, person: PrincipalId, required: Role) -> bool {
        role(person, &self.roles).is_some_and(|current| current >= required)
    }

    /// Decides whether a request that is sent with this person's access may carry
    /// a value to the service.
    fn may_send(
        &mut self,
        sink: &SinkSpec,
        person: PrincipalId,
        value: &TimedLabel,
        now_ms: i64,
    ) -> Result<Access> {
        let facts = sender_facts(self.space, &self.roles, person);
        let now = u64::try_from(now_ms / 1000).unwrap_or(0);
        let person = make_principal(now, &facts);
        let asking = Clearance::new(&person, &[], self.labels.position(), None);
        self.labels
            .may_send(&asking, value, sink.recipient)
            .map_err(|error| {
                eprintln!("Cannot check the request label: {error}");
                Error::Format("Request label")
            })
    }
}

/// A verified effect site's inputs. The request label belongs to the event's space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxRequest {
    pub sink_id: SinkId,

    /// The person whose access decides what the request can carry.
    pub person: PrincipalId,
    pub site: SiteId,
    pub ordinal: u64,
    pub payload_bytes: Vec<u8>,
    /// The author's key of a model request (EFFECT-86). It names the answer, and
    /// the destination does not get it. It is empty for any other request.
    pub replay_key: Vec<u8>,

    /// Covers every nested value and what decided that the request is made.
    pub request_label: LabelClassId,
    pub expires_at_ms: i64,
    pub response_target: EventTarget,
    pub response_role: Option<Role>,

    /// The plan of the receiver, if a handler that the event calls in another
    /// instance makes the request.
    pub response_plan: Option<[u8; 32]>,
}

/// A page or a rule reads the answer from the row that asks. Exactly those
/// who may read the request read the answer, and nothing else is written.
pub fn page_request(repeatable: bool, owning_row: Option<&[u8; 32]>) -> bool {
    repeatable && owning_row.is_some()
}

fn required_role(of_page: bool, receiver: Option<Role>) -> Role {
    receiver.unwrap_or(if of_page { Role::Reader } else { Role::Writer })
}

/// Uses the same DATA-17 cause as the allocation at this effect site.
pub fn idempotency_key(
    space: &SpaceIdentity,
    ingress: u64,
    site: SiteId,
    ordinal: u64,
) -> RequestId {
    *mint(
        space,
        &Cause::Created {
            ingress,
            site,
            ordinal,
        },
    )
    .as_bytes()
}

fn current_labels(store: &Store) -> Result<LabelStore> {
    LabelStore::open(store).map_err(|_| Error::Format("Cannot resolve outbox labels"))
}

/// The services that the operator configured.
pub struct OutboxCheck<'a> {
    pub sinks: &'a BTreeMap<SinkId, SinkSpec>,
}

impl OutboxCheck<'_> {
    /// Submits handler or rule overlays through the sequencer. The joined
    /// request class must be installed with the plan's other data classes.
    pub fn submit(
        &self,
        sequencer: &mut Sequencer<'_>,
        events: Vec<QueuedEvent>,
        options: BatchOptions<'_>,
        run: impl FnMut(
            &QueuedEvent,
            &mut OverlayView<'_>,
        ) -> Result<(EventOverlay, Vec<OutboxRequest>)>,
    ) -> Result<BatchReport> {
        self.submit_using(
            sequencer,
            events,
            options,
            run,
            |seq, events, handler, options| seq.submit(events, handler, options),
        )
    }

    /// Applies outbox authorization and durable bindings to the host's batch writer.
    pub fn submit_using(
        &self,
        sequencer: &mut Sequencer<'_>,
        events: Vec<QueuedEvent>,
        mut options: BatchOptions<'_>,
        mut run: impl FnMut(
            &QueuedEvent,
            &mut OverlayView<'_>,
        ) -> Result<(EventOverlay, Vec<OutboxRequest>)>,
        submit: impl FnOnce(
            &mut Sequencer<'_>,
            Vec<QueuedEvent>,
            &mut dyn commonfabric_core_store::sequencer::BatchHandler,
            BatchOptions<'_>,
        ) -> Result<BatchReport>,
    ) -> Result<BatchReport> {
        let store = sequencer.store();
        let identity = store.space_identity()?;
        let mut senders = Senders::new(self.sinks, store)?;
        let batch = sequencer
            .durable()
            .batch
            .checked_add(1)
            .ok_or(Error::Format("Batch limit reached"))?;
        let bindings = RefCell::new(Vec::new());
        let staged = RefCell::new(Vec::new());
        let invalid = std::cell::Cell::new(None);
        let mut handler = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
            staged.borrow_mut().clear();
            let (mut overlay, requests) = run(event, view)?;
            invalid.set((!overlay.outbox.is_empty()).then_some(RefusalReason::Fault));
            for request in requests {
                let Some(sink) = senders.sink(&request.sink_id) else {
                    invalid.set(Some(RefusalReason::from(ReasonClass::Unsupported(
                        commonfabric_core_store::schema::outcome::Unsupported::Service,
                    ))));
                    break;
                };
                let Some(value) = senders.labels.label(request.request_label).cloned() else {
                    eprintln!("Missing label of an outgoing request");
                    invalid.set(Some(RefusalReason::Fault));
                    break;
                };
                let of_page =
                    page_request(sink.repeatable, request.response_target.owning_row.as_ref());
                let required = required_role(of_page, request.response_role);
                if !senders.admits(request.person, required) {
                    let class =
                        ReasonClass::missing_role(role(request.person, &senders.roles), required);
                    invalid.set(Some(RefusalReason::from(class)));
                    break;
                }
                match senders.may_send(sink, request.person, &value, event.admitted_at_ms) {
                    Ok(Access::Allowed) => {}
                    Ok(Access::Refused(denied)) => {
                        invalid.set(Some(RefusalReason::Denied(
                            commonfabric_core_store::schema::outcome::Reason::label(denied, None),
                        )));
                        break;
                    }
                    Err(error) => {
                        eprintln!("Cannot check an outgoing request: {error:?}");
                        invalid.set(Some(RefusalReason::Fault));
                        break;
                    }
                }
                let shape = match senders.labels.dictionary().resolve(&value) {
                    Ok(shape) => shape,
                    Err(error) => {
                        eprintln!("Cannot resolve the outgoing request label: {error}");
                        invalid.set(Some(RefusalReason::Fault));
                        break;
                    }
                };
                let key = idempotency_key(&identity, event.ingress, request.site, request.ordinal);
                overlay.outbox.push(OutboxEntry {
                    idempotency_key: key,
                    sink: request.sink_id.to_vec(),
                    payload: request.payload_bytes,
                    label: request.request_label,
                    principal: request.person.0,
                    expires_at_ms: request.expires_at_ms,
                });
                staged.borrow_mut().push((
                    key,
                    event.admitted_at_ms,
                    sink.repeatable,
                    Binding {
                        idempotent: sink.idempotent,
                        response_label: Label {
                            confidentiality: shape.confidentiality().to_vec(),
                            integrity: sink.integrity.clone(),
                        },
                        response_role: request.response_role,
                        plan: request.response_plan,
                        instance: request.response_target.instance,
                        handler: request.response_target.handler,
                        owning_row: request.response_target.owning_row,
                    },
                ));
            }
            Ok(overlay)
        };
        let mut check = |event: &QueuedEvent, view: &OverlayView<'_>, overlay: &EventOverlay| {
            if let Some(reason) = invalid.take() {
                return Err(reason);
            }
            if let Some(other) = options.check.as_deref_mut() {
                other.check(event, view, overlay)?;
            }
            let actor = PrincipalId(event.principal);
            let requests = staged.take();
            if !requests.is_empty() {
                bindings.borrow_mut().push((event.ingress, actor, requests));
            }
            Ok(())
        };
        let plane = options.write_plane.take();
        let committed = &bindings;
        submit(
            sequencer,
            events,
            &mut handler,
            BatchOptions {
                check: Some(&mut check),
                write_plane: Some(Box::new(move |writer, records| {
                    if let Some(write) = plane {
                        write(writer, records)?;
                    } else if !records.is_empty() {
                        return Err(Error::Format("Missing plane writer"));
                    }
                    for (ingress, actor, requests) in committed.take() {
                        // The sequencer can refuse a checked event when the
                        // batch exceeds its page bound.
                        if writer.applied_batch(ingress, actor)?.is_none() {
                            continue;
                        }
                        for (key, time, repeatable, binding) in requests {
                            bind(writer, batch, key, time, repeatable, &binding)?;
                        }
                    }
                    Ok(())
                })),
                call: options.call,
                coarse_time_ms: options.coarse_time_ms,
                signer_keys: options.signer_keys,
                signatures: options.signatures,
                remote_basis: options.remote_basis,
                partition_principals: options.partition_principals,
                derive: options.derive.as_mut().map(|hook| {
                    &mut **hook as &mut dyn commonfabric_core_store::sequencer::DeriveHook
                }),
            },
        )
    }

    /// Checks the roles again on every attempt, including crash retries. The
    /// connector decides whether the service still takes such a request.
    pub fn verify(
        &self,
        store: &Store,
        request: &Request,
        now_ms: i64,
    ) -> std::result::Result<&SinkSpec, Failure> {
        match self.recheck(store, request, now_ms) {
            Ok(Ok(sink)) => Ok(sink),
            Ok(Err((failure, _))) => Err(failure),
            Err(error) => {
                eprintln!("Cannot check an outgoing request: {error}");
                Err(Failure::Denied)
            }
        }
    }

    /// An event gets the reason. The dispatcher persists only its fixed
    /// failure code, including the cancellation of an unreadable page.
    pub fn verify_event(
        &self,
        store: &Store,
        request: &Request,
        now_ms: i64,
    ) -> Result<std::result::Result<&SinkSpec, Reason>> {
        Ok(self
            .recheck(store, request, now_ms)?
            .map_err(|(_, reason)| reason))
    }

    fn recheck(
        &self,
        store: &Store,
        request: &Request,
        now_ms: i64,
    ) -> Result<std::result::Result<&SinkSpec, (Failure, Reason)>> {
        if request.canceled {
            return Ok(Err((Failure::Canceled, Reason::guard())));
        }
        if now_ms >= request.expires_at_ms {
            return Ok(Err((Failure::Expired, Reason::guard())));
        }
        if !request.digest_matches() {
            return Ok(Err((Failure::Digest, Reason::invalid())));
        }
        let mut senders = Senders::new(self.sinks, store)?;
        let of_page = page_request(request.repeatable, request.binding.owning_row.as_ref());
        let required = required_role(of_page, request.binding.response_role);
        let admitted = senders.admits(request.principal, required);
        if !of_page && !admitted {
            let class =
                ReasonClass::missing_role(role(request.principal, &senders.roles), required);
            let reason = Reason::from_class(class).ok_or(Error::Format("Missing request role"))?;
            return Ok(Err((Failure::Canceled, reason)));
        }
        let gone = if request.attempt == 0 {
            Failure::Canceled
        } else {
            Failure::Destination
        };
        let Some(sink) = senders.sink(&request.sink_id) else {
            return Ok(Err((gone, Reason::unavailable())));
        };
        if of_page && !sink.repeatable {
            return Ok(Err((gone, Reason::unavailable())));
        }
        // The service may have done what an earlier attempt asked for.
        if request.state == State::Pending && request.attempt > 0 && !sink.idempotent {
            return Ok(Err((Failure::Destination, Reason::unavailable())));
        }
        let value = senders
            .labels
            .label(request.request_label)
            .cloned()
            .ok_or(Error::Format("Missing request label"))?;
        if !admitted {
            return Ok(Err((Failure::Canceled, Reason::not_found())));
        }
        let checked = senders.may_send(sink, request.principal, &value, now_ms)?;
        if let Access::Refused(denied) = checked {
            let failure = if of_page {
                Failure::Canceled
            } else {
                Failure::Denied
            };
            return Ok(Err((failure, Reason::label(denied, None))));
        }
        Ok(Ok(sink))
    }
}

/// Applies EFFECT-12 before any send, including when replay reinstates
/// a request after the dispatcher has opened.
pub fn recover(
    outbox: &mut Outbox,
    id: RequestId,
    sinks: &BTreeMap<SinkId, SinkSpec>,
) -> Result<Option<Request>> {
    let request = outbox.recover(id)?;
    let response = match request.state {
        State::Sent => {
            outbox
                .egress(id, request.attempt)?
                .ok_or(Error::Format("Missing egress record"))?
                .response
        }
        // The operator can bring back a service that is gone.
        State::Reserved
            if !request.binding.idempotent
                || sinks.contains_key(&request.sink_id) && !can_resume(&request, sinks) =>
        {
            OutboxResponse::Unknown
        }
        _ => return Ok(Some(request)),
    };
    outbox.settle(&request, response)?;
    Ok(None)
}

/// Requires deduplication at both reservation and retry.
pub fn can_resume(request: &Request, sinks: &BTreeMap<SinkId, SinkSpec>) -> bool {
    request.binding.idempotent
        && sinks
            .get(&request.sink_id)
            .is_some_and(|s| s.sink_id == request.sink_id && s.idempotent)
}

/// Restricts the reconciliation list to the space's current owners.
pub fn reconciliation(outbox: &Outbox, principal: PrincipalId) -> Result<Vec<RequestId>> {
    if role(principal, &SpaceRoles::new(outbox.store().members())) != Some(Role::Owner) {
        return Err(Error::Format("Owner role required"));
    }
    outbox.fenced()
}
