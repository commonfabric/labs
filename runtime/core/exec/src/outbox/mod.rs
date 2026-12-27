//! Checks effect overlays and turns sink outcomes into labeled internal events.

pub mod derived;
pub mod dialog;
pub mod native;
pub use derived::{DerivedRequestKey, DerivedRequests, DerivedState, PayerConfig};

use std::{cell::RefCell, collections::BTreeMap};

use commonfabric_core_ir::identity::{Cause, SiteId, SpaceIdentity, mint};
use commonfabric_core_kernel::{
    Atom, Confidentiality, FactoredLabel, IntegrityAtom, Label, can_write, join_confidentiality,
};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Error, Result, Store},
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    log::RefusalReason,
    outbox::{Binding, Outbox, Request, bind},
    schema::outcome::ReasonClass,
    sequencer::{
        BatchOptions, BatchReport, EventOverlay, OutboxEntry, OverlayView, QueuedEvent, Sequencer,
    },
};

use crate::roles::{Role, SpaceMembers, SpaceRoles, role};

pub use commonfabric_core_store::outbox::{
    Failure, OutboxResponse, RequestId, ResponseEvent, SinkId, State,
};

/// An installed service. Its name, kind and response headers determine its ID.
/// Only the response label is interned, never the sink ceiling (LABEL-8).
#[derive(Clone, Debug)]
pub struct SinkSpec {
    pub sink_id: SinkId,
    pub ceiling: Confidentiality,
    pub integrity: Vec<IntegrityAtom>,
    pub response_confidentiality: Confidentiality,
    pub repeatable: bool,
    pub idempotent: bool,
    pub max_retries: u32,

    /// Maximum size of the encoded response. Chunks that only preview it have
    /// the same limit of their own.
    pub max_response_bytes: usize,
    pub recipient: Recipient,
}

/// Who learns what a service receives.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Recipient {
    /// The service alone. An answer depends on nothing that another request sent.
    #[default]
    Deployment,
    /// Others can see what arrives, or read it back later.
    Everyone,
}

impl SinkSpec {
    /// Whether a request may leave a space with these `roles`. Data without
    /// declared readers has no label that names the readers of its space. So a
    /// service whose recipient is everyone takes requests only from a space that
    /// everybody may read.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/166
    pub fn serves(&self, roles: &SpaceRoles) -> bool {
        self.recipient == Recipient::Deployment || roles.everyone_reads()
    }

    pub fn fits(&self, source: &Label) -> bool {
        let ceiling = Label {
            confidentiality: self.ceiling.clone(),
            ..Default::default()
        };
        !self.ceiling.iter().any(Vec::is_empty)
            && FactoredLabel::try_from(ceiling.clone()).is_ok()
            && FactoredLabel::try_from(self.stamp(source)).is_ok()
            && !self
                .response_confidentiality
                .iter()
                .flatten()
                .any(|a| matches!(a, Atom::Expires(_) | Atom::Ttl(_)))
            && can_write(source, &ceiling)
    }

    fn stamp(&self, source: &Label) -> Label {
        Label {
            confidentiality: join_confidentiality(
                &source.confidentiality,
                &self.response_confidentiality,
            ),
            integrity: self.integrity.clone(),
        }
    }
}

/// A verified effect site's inputs. Both classes belong to the event's space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxRequest {
    pub sink_id: SinkId,
    pub site: SiteId,
    pub ordinal: u64,
    pub payload_bytes: Vec<u8>,
    pub request_label: LabelClassId,
    pub branch_label: LabelClassId,
    pub expires_at_ms: i64,
    pub response_target: EventTarget,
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

/// Unbound deadlines and exchange clauses require a resolved policy at the
/// boundary. Refuse them instead of dropping a condition from the comparison.
fn source_label(labels: &LabelStore, class: LabelClassId) -> Option<Label> {
    let label = labels.dictionary().resolve(labels.label(class)?).ok()?;
    if !label.exchange_units().is_empty() {
        return None;
    }
    Some(Label {
        confidentiality: label.confidentiality().to_vec(),
        integrity: label.integrity().to_vec(),
    })
}

fn current_labels(store: &Store) -> Result<LabelStore> {
    LabelStore::open(store).map_err(|_| Error::Format("Cannot resolve outbox labels"))
}

/// Whether somebody may cause a request, whose answer the space stores.
fn authorized(roles: &SpaceRoles, principal: PrincipalId) -> bool {
    role(principal, roles).is_some_and(Role::can_write)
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
        let roles = SpaceRoles::new(store.members());
        let mut labels = current_labels(store)?;
        let batch = sequencer
            .durable()
            .batch
            .checked_add(1)
            .ok_or(Error::Format("Batch limit reached"))?;
        let bindings = RefCell::new(Vec::new());
        let staged = RefCell::new(Vec::new());
        let invalid = std::cell::Cell::new(false);
        let mut handler = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
            staged.borrow_mut().clear();
            let (mut overlay, requests) = run(event, view)?;
            invalid.set(!overlay.outbox.is_empty());
            for request in requests {
                let Some(sink) = self.sinks.get(&request.sink_id) else {
                    invalid.set(true);
                    break;
                };
                let joined = labels
                    .label(request.request_label)
                    .cloned()
                    .zip(labels.label(request.branch_label).cloned())
                    .and_then(|(payload, branch)| labels.join(&payload, &branch).ok())
                    .and_then(|label| labels.class_id(label.class_id()));
                let Some((class, source)) =
                    joined.and_then(|id| Some((id, source_label(&labels, id)?)))
                else {
                    invalid.set(true);
                    break;
                };
                if sink.sink_id != request.sink_id
                    || !sink.fits(&source)
                    || !sink.serves(&roles)
                    || !authorized(&roles, PrincipalId(event.principal))
                {
                    invalid.set(true);
                    break;
                }
                let key = idempotency_key(&identity, event.ingress, request.site, request.ordinal);
                overlay.outbox.push(OutboxEntry {
                    idempotency_key: key,
                    sink: request.sink_id.to_vec(),
                    payload: request.payload_bytes,
                    label: class,
                    principal: event.principal,
                    expires_at_ms: request.expires_at_ms,
                });
                staged.borrow_mut().push((
                    key,
                    event.admitted_at_ms,
                    sink.repeatable,
                    Binding {
                        idempotent: sink.idempotent,
                        response_label: sink.stamp(&source),
                        instance: request.response_target.instance,
                        handler: request.response_target.handler,
                        owning_row: request.response_target.owning_row,
                    },
                ));
            }
            Ok(overlay)
        };
        let mut check = |event: &QueuedEvent, view: &OverlayView<'_>, overlay: &EventOverlay| {
            if invalid.get() {
                return Err(RefusalReason::class(ReasonClass::Policy));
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
        if request.canceled {
            return Err(Failure::Canceled);
        }
        if now_ms >= request.expires_at_ms {
            return Err(Failure::Expired);
        }
        if !request.digest_matches() {
            return Err(Failure::Digest);
        }
        let roles = SpaceRoles::new(store.members());
        // Nobody asks any more. The page of a derived request can ask again for
        // somebody else, because its row goes with the canceled request.
        if !authorized(&roles, request.principal) {
            return Err(Failure::Canceled);
        }
        // The page of a request that was never sent finds the reason itself, and
        // asks again if the service takes its requests later.
        let gone = match request.attempt {
            0 => Failure::Canceled,
            _ => Failure::Destination,
        };
        let sink = self
            .sinks
            .get(&request.sink_id)
            .filter(|sink| sink.sink_id == request.sink_id && sink.serves(&roles))
            .ok_or(gone)?;
        // The service may have done what an earlier attempt asked for.
        if request.state == State::Pending && request.attempt > 0 && !sink.idempotent {
            return Err(Failure::Destination);
        }
        let labels = current_labels(store).map_err(|_| Failure::Denied)?;
        let source = source_label(&labels, request.request_label).ok_or(Failure::Denied)?;
        if !sink.fits(&source) || sink.stamp(&source) != request.binding.response_label {
            return Err(Failure::Denied);
        }
        Ok(sink)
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
