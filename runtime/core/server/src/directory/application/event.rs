//! Executes an installed verb and commits its row changes and invocation
//! receipt in a single sequencer turn. A press that calls a verb in another
//! space leaves its outcome to the turn that records the last answer.

use super::{Execution, Live, Peer, Projection, Ui, owner};
use crate::session::DeliveryOrigin;
use crate::{
    HostResult,
    auth::did,
    connectors::{Charge, Counted, OutboxDispatcher, Rates, Registry, Service, note, note_refusal},
    describe::verb_role,
    directory::{
        CreationPolicy, SpaceId,
        gesture::{TemplatePress, verify_gesture},
        restore,
        routing::{NOBODY, Publication, RuleWriter, press_id},
        views::{InstancePlan, members_label},
    },
    exec_core::{ExecSpaceCore, Retry, answers::Kept, columns, joined},
    lifecycle::{now, statement},
    plans::verified::{SpacePlans, declared},
    protocol::{
        Disposition, EventMessage, Outcome, ReasonClass, SettledState, Unsupported,
        call::{self, NotKept},
    },
    queue::rejected,
};
use commonfabric_core_abi::collaborative::{EDIT, Submission};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    Datum, Value, client,
    eval::{Evaluator, EventOrigin, event_fields},
    outbox::{
        OutboxCheck, OutboxRequest, OutboxResponse, Recipient, ResponseEvent, derived::LostAnswer,
        page_request,
    },
    roles::{self, SpaceRoles},
    runtime::{Change, Destination, Run, Staged, apply_rows, setter_field},
    space_instance::{
        AdminError, PrincipalId, Role, SpaceInstance, following, needed_role, response_role,
        write_scope,
    },
};
use commonfabric_core_ir::{
    identity::{Id, SiteId},
    plan::*,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::outbox::Outbox;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::{Admission, EventTarget, pending_internal},
    history::{BranchEvent, Error as HistoryError},
    labels::{ConsumedClaim, LabelStore},
    log::{EventOutcome, LoggedArgument, PlaneRecord, RefusalReason},
    members::Members,
    schema::RelationKey,
    sequencer::{
        BatchLimits, BatchOptions, BatchReport, CallCommit, EventOverlay, QueuedEvent, Sequencer,
        SequencerState,
    },
    signers::SignedBy,
};
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use super::{
    compose::{Effects, ProjectionFor, Trail},
    layout,
};
use commonfabric_core_store::schema::outcome::ObservationLabel;
use deliver::{Delivered, Participant, Runs};

/// A refusal before an overlay exists, or a completed answer whose
/// disposition must survive preparation intact.
#[derive(Clone, Debug)]
pub(super) enum Unprepared {
    Refused(call::Reason),
    Answer(Disposition),
}

impl From<call::Reason> for Unprepared {
    fn from(reason: call::Reason) -> Self {
        Self::Answer(Disposition::Refused { reason })
    }
}

impl From<ReasonClass> for Unprepared {
    fn from(class: ReasonClass) -> Self {
        match call::Reason::from_class(class) {
            Some(reason) => Self::Refused(reason),
            None => Self::fault("Missing kernel decision"),
        }
    }
}

impl From<commonfabric_core_exec::Refusal> for Unprepared {
    fn from(reason: commonfabric_core_exec::Refusal) -> Self {
        Self::Answer(reason.disposition())
    }
}

impl Unprepared {
    pub(super) fn fault(error: impl std::fmt::Debug) -> Self {
        eprintln!("Could not prepare an event: {error:?}");
        Self::Answer(Disposition::Fault)
    }
}

impl From<super::pattern::CaptureError> for Unprepared {
    fn from(error: super::pattern::CaptureError) -> Self {
        use super::pattern::CaptureError;
        match error {
            CaptureError::Gone => Self::Refused(call::Reason::not_found()),
            CaptureError::Unavailable => Self::Refused(call::Reason::unavailable()),
            CaptureError::Invalid => Self::Refused(call::Reason::invalid()),
            CaptureError::Fault(error) => Self::fault(error),
        }
    }
}

type Prepared = (EventOverlay, Vec<OutboxRequest>, Effects);

/// Returns the receiver of a verb or the root of a signed creation.
/// A call that leaves the space shares the queue with signed creations.
fn call_target<'a>(plan: &ExecutablePlan, entry: &'a Staged) -> Option<&'a Datum> {
    match &entry.change {
        Change::SendMember(target, ..) => Some(target),
        Change::CreateInstance { instance, .. }
            if let Destination::Instance(site) = entry.destination
                && plan.sub_plans[&site].mode == SubPlanMode::NewSpace =>
        {
            Some(instance)
        }
        _ => None,
    }
}

/// A row that an instance of this event has stored or deleted already.
#[derive(Default)]
struct Placed {
    /// Where the overlay has the row. `None` if the event deletes it.
    at: Option<usize>,
    /// The owner and the position that the row had before the event.
    former: Option<([u8; 32], Option<u64>)>,
}

/// The most instances of one press that only its tab names and whose fields the
/// handler can read. A read of any other one is refused.
const MAX_KEPT: usize = 64;

pub(super) mod calls;
mod deliver;
mod issues;
mod lent;
mod publication;
pub(super) use issues::{CallReads, Settled};
pub(in crate::directory) use issues::{ISSUE_SCANS, RuleKey, RuleRetry};
pub(super) use lent::Borrowed;
pub(in crate::directory) use lent::Lack;
pub(super) use publication::Unpublished;

#[derive(Clone, Copy)]
pub(super) enum Origin<'a> {
    Live(&'a CreationPolicy),
    /// A merge runs an event that a branch recorded. The recorded signer and
    /// delegate describe it. The session that merges can be another one.
    Replay {
        signer: Option<[u8; 32]>,
        delegate: Option<PrincipalId>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    Issue(
        Option<&'a Peer>,
        RuleId,
        ([u8; 32], u32),
        &'a Datum,
        &'a commonfabric_core_kernel::LabelDictionary,
        // The presses that began the chain.
        &'a [String],
        // Whether the person whose act caused this rule can pay for a request.
        bool,
    ),
    Member(RuleId, commonfabric_core_ir::identity::Id),
    Demand(&'a super::demand::Reader<'a>, &'a super::demand::Activation),
    Edit(&'a Peer, &'a EventMessage),
    Verb(&'a Peer, &'a EventMessage, Role, Origin<'a>),
    Call(&'a calls::Received<'a>),
    Response(&'a ResponseEvent),
}

type Prefix = BTreeMap<(RelationKey, [u8; 32]), Row>;

/// A stored index lacks writes from this batch. An edit can also change
/// which rows a filter selects by changing one of its inputs.
fn edited_index(
    mut edits: impl Iterator<Item = RelationId> + Clone,
    seeks: &BTreeMap<(RelationId, SearchIndexId), Vec<u32>>,
    mut filters: impl Iterator<Item = RelationId>,
) -> bool {
    filters.any(|input| edits.clone().any(|relation| relation == input))
        || edits.any(|relation| seeks.keys().any(|&(r, _)| r == relation))
}

#[test]
fn an_edit_of_a_looked_up_list_or_a_window_input_needs_a_full_read() {
    let state = RelationId(1);
    let notes = RelationId(2);
    let people = RelationId(3);
    let seeks = BTreeMap::from([
        ((notes, SearchIndexId(1)), vec![0]),
        ((people, SearchIndexId(1)), vec![1]),
    ]);
    assert!(!edited_index(
        [state].into_iter(),
        &seeks,
        [notes].into_iter()
    ));
    assert!(edited_index(
        [state].into_iter(),
        &seeks,
        [state].into_iter()
    ));
    assert!(edited_index(
        [state, people].into_iter(),
        &seeks,
        std::iter::empty()
    ));
    assert!(!edited_index(
        [notes].into_iter(),
        &BTreeMap::new(),
        std::iter::empty()
    ));
}

pub(in crate::directory) struct Setter {
    pub(in crate::directory) relation: RelationId,
    id: [u8; 32],
    field: u32,
    value: Option<commonfabric_core_store::schema::Value>,
    label: Option<commonfabric_core_store::LabelClassId>,
}

impl Setter {
    pub(in crate::directory) fn payload_bytes(&self) -> usize {
        self.value
            .as_ref()
            .map_or(0, super::subscription::payload_bytes)
    }

    // Apply replacements in burst order to the viewer's checked singleton.
    pub(super) fn apply(&self, rows: &mut [client::ConfirmedRow]) -> Option<()> {
        let row = &mut rows
            .iter_mut()
            .find(|r| r.relation == self.relation && r.row.id == self.id)?
            .row;
        if let Some(value) = &self.value {
            row.fields.insert(self.field, value.clone());
        } else {
            row.fields.remove(&self.field);
        }
        if let Some(label) = self.label {
            row.field_labels.insert(self.field, label);
        } else {
            row.field_labels.remove(&self.field);
        }
        Some(())
    }
}

impl super::Worker {
    fn filter_receipt(
        &self,
        store: &Store,
        peer: &Peer,
        m: &EventMessage,
        outcome: &mut Outcome,
    ) -> HostResult<()> {
        if let Outcome::Receipt(receipt) = outcome {
            m.outcome_target().ok_or("Invalid invocation site")?;
            if m.handler == EDIT {
                crate::exec_core::hide_version(receipt);
            }
            self.receipts.deliver_in(
                store,
                &peer.verified,
                m.instance.as_slice().try_into()?,
                receipt,
                Some(&self.plans),
            )?;
        }
        Ok(())
    }
}

/// Whether a batch changed only rows that belong to the person who acted. A row
/// of a relation that the plan does not know can belong to anybody.
fn changes_one_person(report: &BatchReport, plan: &ExecutablePlan) -> bool {
    !report.wal_retried
        && report.removed.is_empty()
        && report.parts.iter().all(|(_, partition)| *partition != 0)
        && report.outbox.is_empty()
        && report.rule_firings.is_empty()
        && report.changed.iter().all(|(key, _)| {
            let relation = plan.relations.get(&key.relation);
            key.lineage == plan.header.lineage
                && relation.is_some_and(|relation| relation.scope == Scope::PerUser)
        })
}

impl Live {
    fn local_setter_rows(
        &self,
        instance: [u8; 32],
        configured: bool,
        overlay: &EventOverlay,
        requests: &[OutboxRequest],
        effects: &Effects,
        setter: Option<(FieldId, &Row)>,
    ) -> bool {
        !(!requests.is_empty()
            || !effects.same_changes(&Effects::default())
            || !effects.external.is_empty()
            || !effects.basis.is_empty()
            || !effects.positions.is_empty()
            || !overlay.version_guards.is_empty()
            || !overlay.deletes.is_empty()
            || !overlay.plane_records.is_empty()
            || !overlay.commit_decision.applied()
            || !overlay.outbox.is_empty()
            || !overlay.rule_firings.is_empty()
            || effects.issue_result.is_some()
            || !self.notes.busy_sources.borrow().is_empty()
            || overlay.upserts.iter().any(|(key, row)| {
                row.occurrence.is_some()
                    || row.partition != 0
                    || row.expiry.is_some()
                    || row.issuer.is_some()
                    || row.owner != instance
                    || !row.reference_labels.is_empty()
                    || row
                        .visibility
                        .values()
                        .any(|&id| id != self.application.public)
                    || [
                        row.labels.existence,
                        row.labels.link,
                        row.labels.integrity,
                        row.labels.derived,
                        row.labels.declared,
                    ]
                    .into_iter()
                    .any(|id| id != self.application.public)
                    || !self.public_setter(row, setter)
                    || row.id
                        != *if configured {
                            crate::exec_core::install::space_state(
                                &self.application.identity,
                                commonfabric_core_ir::identity::Id::from_bytes(instance),
                                key.lineage,
                                key.relation,
                            )
                        } else {
                            client::session_key(instance, key.relation, 0).id
                        }
                        .as_bytes()
            }))
    }

    /// A reviewed sibling can already carry a certificate. A verified
    /// setter exposes only its public column and must carry every labeled
    /// sibling through with its stored value and class unchanged.
    fn public_setter(&self, row: &Row, setter: Option<(FieldId, &Row)>) -> bool {
        let public = self.application.public;
        let all_public = || row.field_labels.values().all(|&id| id == public);
        let Some((field, prior)) = setter else {
            return all_public();
        };
        if row
            .field_labels
            .get(&field.0)
            .is_some_and(|&id| id != public)
        {
            return false;
        }
        row.field_labels
            .iter()
            .chain(&prior.field_labels)
            .all(|(id, &class)| {
                class == public
                    || (row.field_labels.get(id) == prior.field_labels.get(id)
                        && row.fields.get(id) == prior.fields.get(id))
            })
    }

    /// An unsealed setter must be independent of every preceding step.
    /// Check the verified handler and the actual effects before projecting.
    pub(in crate::directory) fn speculative_setter(
        &self,
        peer: &Peer,
        m: &EventMessage,
        settings: &CreationPolicy,
    ) -> Option<Setter> {
        let (_, mut overlay, field) = self
            .prepare_setter(peer, m, settings, true, &Prefix::new())
            .ok()?;
        let (key, mut row) = overlay.upserts.pop()?;
        Some(Setter {
            relation: key.relation,
            id: row.id,
            field: field.0,
            value: row.fields.remove(&field.0),
            label: row.field_labels.remove(&field.0),
        })
    }

    fn prepare_setter(
        &self,
        peer: &Peer,
        m: &EventMessage,
        settings: &CreationPolicy,
        preview: bool,
        prefix: &Prefix,
    ) -> Result<(QueuedEvent, EventOverlay, FieldId), Unprepared> {
        let (instance, installed, handler, role) = self
            .authorize(peer, m, None)
            .map_err(|_| ReasonClass::Invalid)?;
        let actor = peer.session.principal;
        let plan = &installed.plan;
        let configured = crate::exec_core::install::is_configured(
            self.core.store(),
            plan.header.lineage,
            instance,
        )
        .map_err(|_| ReasonClass::Unavailable)?;
        if !peer.direct()
            || !peer.verified.unrestricted()
            || peer.session.acts_for
            || peer.access(self).is_none_or(|r| !r.can_write() || r < role)
            || !self.core.admits_verb(actor, Some(role))
            || !peer.permits_event(m)
            || Some(installed.hash.0) != m.plan
            || m.owning_row.is_some()
            || installed.ui.is_some()
            || !plan.rules.is_empty()
            || !plan.effects.is_empty()
            || !plan.sub_plans.is_empty()
            // Reviewed siblings can disclose a public setter's value. The
            // setter itself must pass verification and the public-row check.
            // Singleton contracts keep their writer clause in the lock
            // both before and after adding the mandatory UI condition.
            || plan.policies.values().any(|p| {
                p.condition(atom_kind::REVIEWED_HANDLER).is_none()
                    && !p.condition(atom_kind::HANDLER)
                        .and_then(PolicyAtom::writer)
                        .is_some_and(|(id, _)| plan.interface.reviewed_writers.contains(&id))
            })
            || !configured && (!plan.interface.requires.is_empty()
                || plan.inputs.values().any(|i| i.wish.is_some()))
            || settings.requires_review(installed.hash, &installed.plan, handler)
            || plan.interface.opened_handlers.contains(&handler)
            || plan
                .relations
                .values()
                .any(|r| (!configured && r.scope != Scope::PerSpace) || r.allow_skip)
            || self.application.supplied.contains(installed.hash)
        {
            return Err(ReasonClass::Invalid.into());
        }
        if !installed
            .checked()
            .ok_or(ReasonClass::Invalid)?
            .verified()
            .speculative_setter(handler)
        {
            return Err(ReasonClass::Invalid.into());
        }
        let message = self.resolve_arguments(peer, m, &installed, handler, installed.hash)?;
        let time = now();
        if m.created_at_ms > (time + settings.clock_lead_ms.unwrap_or(60_000)) as f64
            || m.created_at_ms
                < time.saturating_sub(
                    commonfabric_core_store::events::AdmissionConfig::default().retry_window_ms,
                ) as f64
        {
            return Err(ReasonClass::Invalid.into());
        }
        let queued = QueuedEvent {
            ingress: 0,
            principal: actor.0,
            target: EventTarget {
                instance,
                handler: m.handler,
                owning_row: None,
            }
            .encode(),
            retry_key: Some(m.client_event_id.clone()),
            plan_hash: installed.hash.0,
            arguments: vec![LoggedArgument {
                value: message.arguments.clone(),
                label: self.application.public,
            }],
            evidence: None,
            admitted_at_ms: time as i64,
            random_seed: [0; 32],
            provenance: None,
        };
        let prepared = binding::Reader::with_snapshot(&self.reader, time / 1000, || {
            self.execution().prepare(
                Input::Verb(peer, &message, role, Origin::Live(settings)),
                &installed,
                instance,
                handler,
                &queued,
                &self.application.effects,
                preview,
                now() as i64,
                Some(prefix),
                None,
            )
        })
        .map_err(|_| ReasonClass::Unavailable)?;
        // A source in use can withhold a value, or make the handler fail.
        if !self.notes.busy_sources.borrow().is_empty() {
            return Err(ReasonClass::Unavailable.into());
        }
        let (overlay, requests, effects) = prepared?;
        if let EventOutcome::Invocation {
            receipt,
            applied: false,
        } = &overlay.commit_decision
        {
            return Err(Unprepared::Answer(receipt.disposition.clone()));
        }
        let field = setter_field(plan, handler).ok_or(ReasonClass::Invalid)?;
        let [(key, row)] = overlay.upserts.as_slice() else {
            return Err(ReasonClass::Invalid.into());
        };
        let prior = if plan.interface.reviewed_writers.is_empty() {
            None
        } else {
            self.reader
                .borrow_mut()
                .read(|s| s.get(*key, &row.id))
                .map_err(|_| ReasonClass::Unavailable)?
        };
        if plan.relations[&key.relation].scope != Scope::PerSpace
            || !self.local_setter_rows(
                instance,
                configured,
                &overlay,
                &requests,
                &effects,
                prior.as_ref().map(|row| (field, row)),
            )
        {
            return Err(ReasonClass::Invalid.into());
        }
        Ok((queued, overlay, field))
    }

    /// Installs the net row keys only after the sequencer has synced the batch.
    pub(super) fn install_batch(
        engine: &mut Option<super::super::engine::Engine>,
        application: &mut super::Worker,
        store: Store,
        report: &BatchReport,
    ) -> HostResult<Store> {
        Self::install_batch_for(
            engine,
            application,
            store,
            report,
            None,
            Default::default(),
            DeliveryOrigin::Other,
        )
        .map(|(store, _)| store)
    }

    fn install_batch_for(
        engine: &mut Option<super::super::engine::Engine>,
        application: &mut super::Worker,
        store: Store,
        report: &BatchReport,
        labels: Option<Box<LabelStore>>,
        combine: std::collections::BTreeSet<SpaceId>,
        origin: DeliveryOrigin,
    ) -> HostResult<(Store, crate::directory::engine::BrowserFrames)> {
        // Only a contiguous application batch preserves the provider set.
        application
            .plans
            .advance(&store, report.durable.generation, report.durable.batch);
        if !report.removed.is_empty()
            && let Some(directory) = application.directory.upgrade()
        {
            directory.columns.removed(application.space_id, report);
        }

        application.event_rows.get_mut().committed(report);
        application.changed = Some((
            report.durable.batch,
            report.changed.iter().map(|(_, id)| *id).collect(),
        ));
        // The commit can add classes, consume a claim or change policies.
        let labels = match labels {
            Some(labels) if store.read(|s| Ok(labels.current_for_event(s, &store)))? => *labels,
            _ => LabelStore::open(&store)?,
        };
        let Some(queue) = engine.take() else {
            application
                .space
                .get_mut()
                .as_mut()
                .ok_or("Missing space engine")?
                .directory_committed(&store, &labels, report)?;
            return Ok((store, BTreeMap::new()));
        };
        let delta = BatchReport {
            durable: report.durable.clone(),
            changed: report.changed.clone(),
            reshaped: report.reshaped.clone(),
            parts: report.parts.clone(),
            ..Default::default()
        };
        let (queue, store, state, frame) = queue.committed(
            store,
            application.sequencing.state.take(),
            Some(delta),
            labels,
            combine,
            origin,
        )?;
        application.sequencing.state = state;
        *engine = Some(queue);
        Ok((store, frame))
    }

    /// Batch plain local row verbs. A retry, a guard, a derived read or
    /// another plane ends the prefix before the ordinary path handles it.
    pub(in crate::directory) fn application_group(
        mut self,
        calls: &[(&Peer, &EventMessage)],
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Vec<Outcome>, bool)> {
        let (first, head) = calls[0];
        if head.instance == self.instance
            || first.engine
            || !first.direct()
            || !first.verified.covers(&self.core.space_id())
        {
            return Ok((self, vec![], false));
        }
        let Ok((instance, installed, _, _)) = self.authorize(first, head, None) else {
            return Ok((self, vec![], false));
        };
        let plan = &installed.plan;
        if installed.ui.is_some()
            || !plan.policies.is_empty()
            || !plan.rules.is_empty()
            || !plan.effects.is_empty()
            || !plan.sub_plans.is_empty()
            || plan
                .queries
                .values()
                .any(|q| commonfabric_core_exec::eval::postings::Site::new(plan, q, 0).is_some())
            || !plan.interface.requires.is_empty()
            || plan.inputs.values().any(|i| i.wish.is_some())
            || plan.relations.values().any(|r| r.scope != Scope::PerSpace)
            || plan
                .interface
                .field_scopes
                .values()
                .any(|scope| *scope != Scope::PerSpace)
            || self.application.supplied.contains(installed.hash)
            || self.application.needs_ingress(self.core.store())?
            || !self.readers(instance)?.is_empty()
        {
            return Ok((self, vec![], false));
        }
        // A first write by a new principal may need to install private
        // label classes before it can join this space's ordinary batches.
        let classes = LabelStore::open(self.core.store())?;
        let mut ready = std::collections::BTreeSet::new();
        let mut entries = Vec::new();
        let mut events = Vec::new();
        let mut signer_keys = BTreeMap::new();
        let mut signatures = BTreeMap::new();
        let mut overlays = Vec::new();
        // A panic counts for each event of the group.
        let mut attempts = Vec::new();
        let mut prefix = Prefix::new();
        let mut bytes = 0usize;
        let time = self.application.sequencing.event_time(self.core.store())?;
        for &(peer, m) in calls {
            let actor = peer.session.principal;
            let stamp = now();
            if peer.engine
                || !peer.direct()
                || peer.provenance().is_some()
                || statement::read(&m.statement).is_err()
                || !peer.verified.covers(&self.core.space_id())
                || m.instance != instance
                || m.evidence.is_some()
                || peer.verified.paired_bytes(m).is_some()
                || m.owning_row.is_some()
                || !m.dependencies.is_empty()
                || m.client_event_id.len() != 32
                || !matches!(m.session_values.as_slice(), [] | [0, 0, 0, 0])
                || m.plan.is_some_and(|h| h != installed.hash.0)
                || !m.created_at_ms.is_finite()
                || m.created_at_ms
                    < stamp as f64
                        - commonfabric_core_store::events::AdmissionConfig::default()
                            .retry_window_ms as f64
                || m.created_at_ms > stamp as f64 + settings.clock_lead_ms.unwrap_or(60_000) as f64
                || !peer.permits_event(m)
            {
                break;
            }
            let Ok((_, _, handler, role)) = self.authorize(peer, m, None) else {
                break;
            };
            // An event that interrupted the server runs alone.
            let Some(attempt) = Attempt::event(&self, actor, m).filter(|a| a.panics() == 0) else {
                break;
            };
            if peer
                .access(&self)
                .is_none_or(|r| !r.can_write() || r < role)
                || !self.core.admits_verb(actor, Some(role))
                || settings.requires_review(installed.hash, &installed.plan, handler)
            {
                break;
            }
            if ready.insert(actor.0)
                && crate::exec_core::principal_labels(actor)
                    .into_iter()
                    .any(|label| {
                        label
                            .try_into()
                            .ok()
                            .and_then(|shape| classes.find_class(&shape))
                            .is_none()
                    })
            {
                break;
            }
            let Ok(message) = self.resolve_arguments(peer, m, &installed, handler, installed.hash)
            else {
                break;
            };
            let target = EventTarget {
                instance,
                handler: m.handler,
                owning_row: None,
            };
            let retry_key = Some(m.client_event_id.clone());
            let Some(Admission::New(entry)) = self.application.reserved()?.admit(
                actor,
                target,
                retry_key.clone(),
                m.created_at_ms as i64,
                now() as i64,
            )?
            else {
                break;
            };
            let mut random_seed = [0; 32];
            getrandom::fill(&mut random_seed)?;
            let queued = QueuedEvent {
                ingress: entry.ingress(),
                principal: actor.0,
                target: target.encode(),
                retry_key,
                plan_hash: installed.hash.0,
                arguments: vec![LoggedArgument {
                    value: message.arguments.clone(),
                    label: self.application.public,
                }],
                evidence: None,
                admitted_at_ms: time,
                random_seed,
                provenance: None,
            };
            attempts.push(attempt);
            #[cfg(test)]
            if let Some(hook) = &settings.before_event {
                hook(m);
            }
            let signed = peer.verified.invocation_proof(m);
            bytes = bytes.saturating_add(submission_len(queued.byte_len(), signed.as_ref()));
            if bytes > BatchLimits::default().max_bytes {
                self.application.reserved()?.release(&entry);
                break;
            }
            let prepared =
                binding::Reader::with_snapshot(&self.reader, time as u64 / 1000, || {
                    self.execution().prepare(
                        Input::Verb(peer, &message, role, Origin::Live(settings)),
                        &installed,
                        instance,
                        handler,
                        &queued,
                        &self.application.effects,
                        true,
                        now() as i64,
                        Some(&prefix),
                        None,
                    )
                })?;
            let Ok((overlay, requests, effects)) = prepared else {
                self.application.reserved()?.release(&entry);
                break;
            };
            if !self.local_setter_rows(instance, false, &overlay, &requests, &effects, None) {
                self.application.reserved()?.release(&entry);
                break;
            }
            for (key, row) in &overlay.upserts {
                prefix.insert((*key, row.id), row.clone());
            }
            entries.push(entry);
            if let Some(proof) = signed {
                signer_keys.insert(queued.ingress, Box::new(proof.key));
                signatures.insert(queued.ingress, proof.signature);
            }
            events.push(queued);
            overlays.push(overlay);
        }
        let mut changed = false;
        let mut replies = Vec::new();
        if events.len() < 2 {
            for entry in entries {
                self.application.reserved()?.release(&entry);
            }
            return Ok((self, replies, false));
        }
        let (mut store, resume) = self.core.pause_rows()?;
        let sequencing = &mut self.application.sequencing;
        let state = sequencing.claim(&mut store, BatchLimits::default())?;
        let mut written = super::Written::default();
        for overlay in &overlays {
            written.add(overlay);
        }
        let mut seq = Sequencer::resume(&mut store, state);
        let coarse_time_ms = time.max(seq.coarse_time_ms());
        if calls[..events.len()]
            .iter()
            .any(|(p, _)| !p.active() || p.verified.live(now().max(coarse_time_ms as u64)).is_err())
        {
            for entry in entries {
                self.application.reserved()?.release(&entry);
            }
        } else {
            let mut overlays = overlays.into_iter();
            let check = OutboxCheck {
                sinks: self.application.effects.specs(),
            };
            let engine = self
                .engine
                .as_mut()
                .map(|e| e.writer())
                .or_else(|| self.application.space.get_mut().as_mut())
                .ok_or("Missing space engine")?;
            let report = check.submit_using(
                &mut seq,
                events,
                BatchOptions {
                    signatures,
                    signer_keys,
                    coarse_time_ms,
                    ..Default::default()
                },
                |_, _| Ok((overlays.next().expect("prepared event"), vec![])),
                |seq, events, handler, options| engine.submit_verbs(seq, events, handler, options),
            );
            sequencing.finish_positions(&report, &written, &[]);
            match report {
                Err(binding::Error::WalBudgetExceeded) => {
                    for entry in entries {
                        self.application.reserved()?.release(&entry);
                    }
                }
                report => {
                    let report = report?;
                    store = Self::install_batch(
                        &mut self.engine,
                        &mut self.application,
                        store,
                        &report,
                    )?;
                    changed = !report.changed.is_empty();
                    if report.outcomes.len() != entries.len() {
                        return Err("Missing group receipt".into());
                    }
                    for ((id, outcome), entry) in report.outcomes.into_iter().zip(entries) {
                        let EventOutcome::Invocation { receipt, .. } = outcome else {
                            return Err("Missing invocation".into());
                        };
                        if id != entry.ingress() {
                            return Err("Mismatched invocation".into());
                        }
                        replies.push(Outcome::receipt(*receipt));
                    }
                }
            }
        }
        self.application.replenish(&mut store)?;
        self.core = resume(store)?;
        for ((peer, message), reply) in calls.iter().zip(&mut replies) {
            self.application
                .filter_receipt(self.core.store(), peer, message, reply)?;
            self.name_lost_fields(peer, reply)?;
        }
        Ok((self, replies, changed))
    }

    /// A handler that changes the member relation refreshes the same readers
    /// and the same ingress queue as the reserved verbs.
    fn after_membership(
        mut self,
        peer: &Peer,
        settings: &CreationPolicy,
        previous: u64,
        frames: &mut crate::directory::engine::BrowserFrames,
        ended: &mut Vec<(u32, u32)>,
    ) -> HostResult<Self> {
        let directory = self
            .application
            .directory
            .upgrade()
            .ok_or("Directory stopped")?;
        let id = self.core.space_id();
        if let Some(queue) = directory.ingress.lock().unwrap().get_mut(&id) {
            queue.refresh(&self);
        }
        if self.core.deleted() {
            self.detach_browsers(peer, ended);
            frames.clear();
            return Ok(self);
        }
        let changes = self.core.store().member_changes_after(previous)?;
        let mut updated = BTreeMap::new();
        self = self
            .withdraw_reader(peer, settings, ended)?
            .refresh_membership(settings, peer.id, &mut updated, &changes)?;
        for (id, delta) in updated {
            let frame = frames.entry(id).or_default();
            super::append_delta(&mut frame.dictionaries, delta.dictionaries)
                .ok_or("Cannot combine membership deliveries")?;
            frame.deltas.extend(delta.deltas);
        }
        if !ended.is_empty() {
            frames.remove(&peer.id);
        }
        Ok(self)
    }

    /// Returns any publication still due after releasing the author's batch.
    pub(in crate::directory) fn application_event(
        self,
        peer: &Peer,
        message: &EventMessage,
        settings: &CreationPolicy,
        registry: &Registry,
        branch: Option<u64>,
    ) -> HostResult<(Self, Option<Outcome>, Option<Publication>)> {
        let target = match self.authorize(peer, message, branch) {
            Ok(target) => target,
            Err(class) => {
                let id = message.instance.as_slice().try_into().ok();
                if class == ReasonClass::NotFound
                    && id.is_some_and(|id| self.withheld(peer, id, branch).is_some())
                {
                    return self.settled(peer, message, rejected(ReasonClass::Unavailable));
                }
                return Ok((self, Some(rejected(class)), None));
            }
        };
        self.invoke_application(
            peer, message, settings, registry, branch, target, false, None,
        )
    }

    /// Whether a system pattern takes a verb from a session. Any other pattern
    /// does.
    fn system_admits(&self, hash: PlanHash, verb: u32, acting: Acting) -> Result<(), ReasonClass> {
        if let Some(release) = self.application.supplied.proposals(hash) {
            if acting.principal.0 != self.core.space_id() || release.propose.is_none() {
                return Err(ReasonClass::Unsupported(Unsupported::Proposal));
            }
            if release.propose != Some(verb) {
                // An agent cannot press for its person.
                if acting.delegated {
                    return Err(ReasonClass::Evidence);
                }
                if !acting.role.is_some_and(Role::is_owner) {
                    return Err(ReasonClass::SCOPE);
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn invoke_application(
        mut self,
        peer: &Peer,
        message: &EventMessage,
        settings: &CreationPolicy,
        registry: &Registry,
        branch: Option<u64>,
        (instance, mut installed, handler, required): (SpaceId, InstancePlan, HandlerId, Role),
        native: bool,
        mut application: Option<Box<super::windows::Application>>,
    ) -> HostResult<(Self, Option<Outcome>, Option<Publication>)> {
        let actor = peer.session.principal;
        if peer.access(&self).is_none_or(|r| r < required)
            || !self.core.admits_verb(actor, Some(required))
        {
            let class = peer.missing_role(&self, required);
            return Ok((self, Some(rejected(class)), None));
        }
        let mut staged_issues = false;
        let editor = message.handler == EDIT && native && installed.ui.is_some();
        if editor
            && (message.evidence.is_some()
                || message.owning_row.is_some()
                || !message.session_values.is_empty()
                || !message.dependencies.is_empty()
                || Submission::decode(&message.arguments).is_none())
        {
            return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
        }
        let opened = peer.engine && installed.plan.interface.opened_handlers.contains(&handler);
        let proposals = settings.supplied.proposals(installed.hash);
        let proposes = proposals.is_some_and(|r| r.propose == Some(message.handler));
        let acting = Acting {
            principal: actor,
            role: peer.access(&self),
            delegated: peer.session.acts_for,
        };
        let taken = if branch.is_some() && proposals.is_some() {
            Err(ReasonClass::Unsupported(Unsupported::Branch))
        } else {
            self.system_admits(installed.hash, message.handler, acting)
        };
        if let Err(class) = taken {
            return Ok((self, Some(rejected(class)), None));
        }
        if message.client_event_id.len() < 16 {
            return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
        }
        let stated = match statement::read(&message.statement) {
            Ok(stated) => stated,
            Err(reason) => return Ok((self, Some(Outcome::rejected(reason)), None)),
        };
        let ui = installed.ui.as_ref();
        // CLIENT-18: a row that the session was never sent does not exist for it.
        let space = self.core.space_id();
        let unsent = |row: &Vec<u8>| {
            let id = row.as_slice().try_into();
            id.is_ok_and(|id| !peer.ids.lock().unwrap().contains(space, id))
        };
        if ui.is_none() && message.owning_row.as_ref().is_some_and(unsent) {
            return Ok((self, Some(rejected(ReasonClass::NotFound)), None));
        }
        if ui.is_none()
            && (!matches!(message.session_values.as_slice(), [] | [0, 0, 0, 0])
                || message.owning_row.is_some())
            || (!message.dependencies.is_empty()
                && (ui.is_none() || branch.is_some() || crate::exec_core::is_refresh(message)))
        {
            return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
        }
        let controls = ui.and_then(|_| {
            let id = branch.unwrap_or(0);
            self.application
                .mounts
                .borrow()
                .get(peer, id, instance, installed.hash)
        });
        if crate::exec_core::is_refresh(message) && ui.is_some() {
            if message.evidence.is_some()
                || message.owning_row.is_some()
                || message.session_values.is_empty()
            {
                return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
            }
            let mounted = branch.is_none()
                && self
                    .engine
                    .as_ref()
                    .is_some_and(|engine| engine.mounted(peer, instance, installed.hash));
            if controls.is_none() && !mounted {
                return Ok((self, Some(rejected(ReasonClass::NotFound)), None));
            }
            let Some((edits, position)) =
                self.refresh_controls(peer, message, instance, &installed, branch)
            else {
                return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
            };
            let origin = peer.verified.delivery_origin(message, true);
            let mut frames = BTreeMap::new();
            if mounted {
                let batch = self.core.store().read(|s| Ok(s.image_positions()?.batch))?;
                let mut engine = self.engine.take().expect("mounted page");
                engine.commit_controls(
                    peer,
                    instance,
                    installed.hash,
                    batch,
                    Some(&edits),
                    None,
                    None,
                    &Default::default(),
                );
                let (store, resume) = self.core.pause_rows()?;
                let labels = LabelStore::open(&store)?;
                let (engine, store, state, deliveries) = engine.committed(
                    store,
                    self.application.sequencing.state.take(),
                    None,
                    labels,
                    [peer.id].into(),
                    origin,
                )?;
                self.engine = Some(engine);
                self.application.sequencing.state = state;
                self.core = resume(store)?;
                frames = deliveries;
            }
            if let Some(controls) = controls {
                controls.lock().expect("branch controls").write(edits, None);
            }
            let outcome = Outcome::Receipt(Box::new(call::Outcome {
                not_kept: vec![],
                observation: peer.verified.entry(Default::default()).map(Box::new),
                generation: self.generation,
                event: Some(message.client_event_id.clone()),
                request: None,
                disposition: Disposition::Committed {
                    positions: call::Positions {
                        space: position,
                        user: None,
                    },
                    result: crate::protocol::Shown::Value(call::Value::Unit),
                    minted: vec![],
                },
            }));
            let publication = Publication::Session(instance, origin);
            if frames.is_empty() {
                return Ok((self, Some(outcome), Some(publication)));
            }
            let reply = crate::protocol::EventOutcome {
                client_event_id: message.client_event_id.clone(),
                kind: outcome,
            };
            self.release_frames([(peer, reply)], frames, true, branch, publication)?;
            return Ok((self, None, None));
        }
        let Some(target) = crate::queue::event_target(message) else {
            return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
        };
        let lookup = |live: &Self, id| {
            live.core
                .branch_receipt(actor, id, target, &message.client_event_id)
                .map_err(|_| "Branch lookup failed")
        };
        if let Some(id) = branch
            && let Some(receipt) = lookup(&self, id)?
        {
            let mut outcome = Outcome::receipt(*receipt);
            self.application
                .filter_receipt(self.core.store(), peer, message, &mut outcome)?;
            return Ok((self, Some(outcome), None));
        }
        // The queue takes the latest writer claim when it publishes a
        // browser frame. Check that claim before reading the log header.
        let time = if native && let Some(queue) = &mut self.engine {
            super::Sequencing::time_at(self.core.store(), Some(queue.paused().sequencing()))?
        } else {
            self.application.sequencing.event_time(self.core.store())?
        };
        if peer.verified.live(now()).is_err() || !peer.active() {
            let ended = ReasonClass::ENDED;
            return Ok((self, Some(rejected(ended)), None));
        }
        if branch.is_none() && self.await_call(peer, message, opened)? {
            return Ok((self, None, None));
        }
        if branch.is_some() {
            self = self.prepare_actor(actor, instance, &installed, settings)?;
        }
        let mut labels = LabelStore::open(self.core.store())?;
        let before = labels.next_class(0)?;
        let mut certificates = Vec::new();
        // Directory instances can receive an event before any subscription.
        if branch.is_none() {
            for label in crate::exec_core::certification_labels(&installed.plan, actor)
                .chain(crate::exec_core::principal_labels(actor))
                .chain(super::Worker::delegate_labels(
                    actor,
                    peer.provenance().as_ref(),
                ))
            {
                if labels.find_class(&label.clone().try_into()?).is_none() {
                    certificates.push(label);
                }
            }
            certificates.extend(self.missing_audiences(
                actor,
                instance,
                &installed,
                &mut labels,
            )?);
        }
        let home = installed.plan.reads_home();
        let bound = statement::write_floor(peer.verified.write_bound(), stated.as_ref());
        let direct_prompt = !editor
            && !peer.session.acts_for
            && bound.is_none()
            && installed.plan.handlers[&handler]
                .effects
                .effects
                .iter()
                .any(|&id| {
                    registry
                        .service(&installed.plan.effects[&id].sink)
                        .is_some_and(|service| registry.is_harness(&service.spec.sink_id))
                });
        let mut argument_class = self.application.public;
        let mut capture_class = None;
        // Replay uses the label on the logged argument, including on a branch.
        if bound.is_some()
            || (branch.is_none() && (home || direct_prompt || !certificates.is_empty()))
        {
            let (mut store, resume) = self.core.pause_rows()?;
            if home && branch.is_none() {
                self.application.homes.prepare_labels_with(
                    actor,
                    Some(&peer.verified),
                    &mut store,
                    &mut labels,
                )?;
            }
            if let Some(floor) = &bound {
                certificates.push(floor.clone());
                if ui.is_some() {
                    let mut capture = authored(actor);
                    capture.confidentiality = floor.confidentiality.clone();
                    certificates.push(capture);
                }
            }
            if direct_prompt {
                certificates.push(authored(actor));
            }
            let mut ids = labels.intern_labels(&mut store, &certificates)?;

            if bound.is_some() && ui.is_some() {
                capture_class = ids.pop();
            }
            if bound.is_some() || direct_prompt {
                argument_class = ids.pop().ok_or("Missing argument label")?;
            }
            self.core = resume(store)?;
        }
        let supplied = ui.and_then(|ui| ui.supplied(&labels, actor));
        let changed = labels.next_class(0)? != before;
        // A part's walk can precede registration of the argument classes.
        if changed && let Some(part) = &mut application {
            part.projection.classes = self
                .reader
                .borrow_mut()
                .read(|s| Ok(LabelStore::load(s)))??;
        }
        // Even an early refusal can return the writer to the queue.
        let retained = if changed && let Some(engine) = &mut self.engine {
            engine.paused().replace_labels(labels);
            None
        } else {
            Some(Box::new(labels))
        };
        let event_labels = super::EventLabels::new(retained);
        let attempt = Attempt::event(&self, actor, message);
        let faulted = attempt
            .as_ref()
            .is_some_and(|a| a.panics() >= Attempt::LIMIT);
        let edit = peer.verified.paired(message);
        // A pair needs consecutive IDs and shares one retry cache until
        // settlement, including when only one ID remains in the block.
        if edit.is_some()
            && self
                .application
                .admission
                .as_ref()
                .is_some_and(|held| held.remaining_ingress() < 2)
        {
            self.application.admission = None;
        }
        if self.application.needs_ingress(self.core.store())? {
            if native
                && let Some(queue) = &self.engine
                && let Some(block) = queue.take_ingress(
                    commonfabric_core_store::events::reserved_bound(self.core.store())?,
                    if edit.is_some() { 2 } else { 1 },
                )
            {
                self.application.admission =
                    Some(commonfabric_core_store::events::ReadAdmission::open(
                        self.core.store(),
                        super::admission_config(),
                        block,
                    )?);
            } else {
                self = self.reserve_ingress()?;
            }
        }
        let mut prefix = Prefix::new();
        let mut paired = None;
        let mut burst_entry = None;
        let mut resolved_pair = None;
        let signature = peer.verified.signature_len(message);
        if let Some(edit) = edit {
            if branch.is_some()
                || edit.plan != Some(installed.hash.0)
                || edit.instance != instance
                || !installed.plan.interface.listing_reads.is_empty()
                || installed.plan.relations.values().any(|r| r.allow_skip)
            {
                return Ok((self, Some(rejected(ReasonClass::Invalid)), None));
            }
            let (mut queued, overlay, _) =
                match self.prepare_setter(peer, &edit, settings, false, &prefix) {
                    Ok(prepared) => prepared,
                    Err(
                        Unprepared::Refused(reason)
                        | Unprepared::Answer(Disposition::Refused { reason }),
                    ) => {
                        let outcome = self.before_admission_reason(peer, reason);
                        return Ok((self, Some(outcome), None));
                    }
                    Err(Unprepared::Answer(Disposition::Undisclosed)) => {
                        let outcome = Outcome::receipt(call::Outcome {
                            event: Some(message.client_event_id.clone()),
                            generation: self.generation,
                            request: None,
                            disposition: Disposition::Undisclosed,
                            observation: None,
                            not_kept: vec![],
                        });
                        return Ok((self, Some(outcome), None));
                    }
                    Err(Unprepared::Answer(Disposition::Fault)) => {
                        return Ok((self, Some(Outcome::Fault), None));
                    }
                    Err(_) => return Ok((self, Some(rejected(ReasonClass::Invalid)), None)),
                };
            let resolved =
                match self.resolve_arguments(peer, message, &installed, handler, installed.hash) {
                    Ok(m) => m,
                    Err(class) => {
                        let outcome = self.before_admission(peer, class);
                        return Ok((self, Some(outcome), None));
                    }
                };
            let mut arguments = vec![LoggedArgument {
                value: resolved.arguments.clone(),
                label: argument_class,
            }];
            if ui.is_some() {
                arguments.push(LoggedArgument {
                    value: resolved.session_values.clone(),
                    label: argument_class,
                });
            }
            let send_bytes = commonfabric_core_store::sequencer::queued_len(
                target.encode().len(),
                Some(&resolved.client_event_id),
                resolved.evidence.as_deref(),
                &arguments,
            );
            if let Some(outcome) = submission_budget(Some(queued.byte_len()), send_bytes, signature)
            {
                return Ok((self, Some(outcome), None));
            }
            resolved_pair = Some(resolved);
            let edit_target = EventTarget {
                instance,
                handler: edit.handler,
                owning_row: None,
            };
            let held = self.application.reserved()?;
            match held.admit(
                actor,
                edit_target,
                Some(edit.client_event_id.clone()),
                edit.created_at_ms as i64,
                now() as i64,
            )? {
                Some(Admission::New(entry)) => {
                    queued.ingress = entry.ingress();
                    burst_entry = Some(entry);
                    queued.admitted_at_ms = time;
                    getrandom::fill(&mut queued.random_seed)?;
                    let (key, row) = &overlay.upserts[0];
                    prefix.insert((*key, row.id), row.clone());
                    paired = Some((queued, overlay));
                }
                _ => return Ok((self, Some(rejected(ReasonClass::Invalid)), None)),
            }
        }
        let admitted_at_ms = now() as i64;
        let Some(decision) = self.application.reserved()?.admit(
            actor,
            target,
            branch.is_none().then(|| message.client_event_id.clone()),
            message.created_at_ms as i64,
            admitted_at_ms,
        )?
        else {
            return Err("Missing ingress reservation".into());
        };
        if !matches!(decision, Admission::New(_))
            && let Some(burst) = &burst_entry
        {
            self.application.reserved()?.release(burst);
        }
        let mut changed = false;
        let mut origin = DeliveryOrigin::Other;
        let mut session_changed = false;
        let mut personal = false;
        let mut returned = None;
        let mut left = None;
        let mut frames = BTreeMap::new();
        let mut others = Vec::new();
        let previous_members = self.core.membership_position();
        let mut journal_guard = None;
        let mut waiting = None;
        let mut removed = Default::default();
        let mut outcome = match decision {
            Admission::Redelivery { outcome, .. } => {
                let EventOutcome::Invocation { receipt, .. } = EventOutcome::decode(&outcome)?
                else {
                    return Err("Missing invocation receipt".into());
                };
                Outcome::receipt(*receipt)
            }
            Admission::Refused(_) => return Ok((self, Some(rejected(ReasonClass::Expired)), None)),
            Admission::InFlight { .. } => return Err("Unexpected concurrent admission".into()),
            Admission::New(entry) => {
                let mut seed = [0; 32];
                getrandom::fill(&mut seed)?;
                let release = |worker: &mut super::Worker| -> HostResult<()> {
                    let held = worker.reserved()?;
                    held.release(&entry);
                    if let Some(burst) = &burst_entry {
                        held.release(burst);
                    }
                    Ok(())
                };
                // The numbers of the arguments belong to the plan that the
                // event names (CALL-8).
                let current = match message.plan {
                    Some(hash) if hash != installed.hash.0 => self
                        .core
                        .executable_bytes(PlanHash(hash))
                        .ok()
                        .flatten()
                        .and_then(|bytes| {
                            self.application.plans.declared(
                                self.core.store(),
                                PlanHash(hash),
                                &bytes,
                            )
                        })
                        .and_then(|old| {
                            crate::describe::moved_arguments(
                                &old,
                                &installed.plan,
                                VerbId(message.handler),
                                &message.arguments,
                            )
                        })
                        .map(|arguments| {
                            let mut moved = message.clone();
                            moved.arguments = arguments;
                            Cow::Owned(moved)
                        }),
                    _ => Some(Cow::Borrowed(message)),
                };
                let signed = peer.verified.invocation_proof(message);
                let resolved = if editor || faulted {
                    Ok(message.clone())
                } else if let Some(resolved) = resolved_pair {
                    Ok(resolved)
                } else if let Some(current) = current {
                    self.resolve_arguments(
                        peer,
                        &current,
                        &installed,
                        handler,
                        application
                            .as_ref()
                            .map_or(installed.hash, |child| child.page),
                    )
                } else {
                    Ok(message.clone())
                };
                let message = match &resolved {
                    Ok(message) => message,
                    Err(class) => {
                        release(&mut self.application)?;
                        let outcome = self.before_admission(peer, *class);
                        return Ok((self, Some(outcome), None));
                    }
                };
                if proposes
                    && commonfabric_core_abi::space::read_arguments(&message.arguments)
                        .and_then(|mut fields| fields.remove(&proposals?.delegate?))
                        != Some(call::Value::text(
                            &did(&peer.session.session_signing_key).as_str().into(),
                        ))
                {
                    release(&mut self.application)?;
                    let refused = ReasonClass::Unsupported(Unsupported::Proposal);
                    return Ok((self, Some(rejected(refused)), None));
                }
                let mut execution = self.execution();
                execution.applied = application.map(|a| Box::new(std::cell::Cell::new(Some(*a))));
                let mut arguments = vec![LoggedArgument {
                    value: message.arguments.clone(),
                    label: argument_class,
                }];
                // A browser invocation retains its session captures for replay.
                // The last argument in each form holds overlay candidate keys.
                if ui.is_some() {
                    let Some(label) = supplied else {
                        release(&mut self.application)?;
                        return Ok((self, Some(Outcome::Fault), None));
                    };
                    // RULING-PENDING(LABEL-92) The same authenticated session
                    // supplies the arguments and session inputs (CLIENT-53).
                    // IDENT-26 floors and delegate provenance remain separate.
                    if bound.is_none() && !peer.session.acts_for {
                        arguments[0].label = label;
                    }
                    // A text submission carries the author's label on its
                    // bytes, but has no tab controls to replay.
                    if !editor {
                        arguments.push(LoggedArgument {
                            value: message.session_values.clone(),
                            label: capture_class.unwrap_or(label),
                        });
                    }
                }
                // Merge admits the branch input under a 32-byte retry key.
                // Reserve its space now so the event can settle on replay.
                let limits = BatchLimits::default();
                let evidence = message.evidence.as_deref();
                let queued_len = if branch.is_some() {
                    entry.queued_len_with_retry_key(&arguments, evidence, Some(&[0; 32]))
                } else {
                    entry.queued_len(&arguments, evidence)
                };
                if submission_len(queued_len, signed.as_ref()) > limits.max_bytes {
                    release(&mut self.application)?;
                    let reason =
                        call::Reason::limited(call::Limit::EventBytes, limits.max_bytes as u64);
                    return Ok((self, Some(Outcome::rejected(reason)), None));
                }
                let mut queued = entry.queue(
                    installed.hash.0,
                    arguments,
                    message.evidence.clone(),
                    time,
                    seed,
                );
                let missing_evidence = !editor
                    && message.evidence.is_none()
                    && settings.requires_review(installed.hash, &installed.plan, handler);
                execution.event_labels = branch.is_none().then_some(&event_labels);
                #[cfg(test)]
                if !faulted && let Some(hook) = &settings.before_event {
                    hook(message);
                }
                let prepared = if faulted {
                    Err(call::Reason::handler())
                } else if missing_evidence || branch.is_some() && message.evidence.is_some() {
                    Err(call::Reason::evidence())
                } else if paired.is_some() {
                    binding::Reader::with_snapshot(&self.reader, time as u64 / 1000, || {
                        execution.prepare(
                            Input::Verb(peer, message, required, Origin::Live(settings)),
                            &installed,
                            instance,
                            handler,
                            &queued,
                            registry,
                            false,
                            now() as i64,
                            Some(&prefix),
                            None,
                        )
                    })?
                } else {
                    let input = if editor {
                        Input::Edit(peer, message)
                    } else {
                        Input::Verb(peer, message, required, Origin::Live(settings))
                    };
                    execution.run(input, &installed, instance, handler, &queued, registry)
                };
                let prepared = prepared.and_then(|writes| {
                    if !writes.2.session.is_empty() {
                        let directory = self
                            .application
                            .directory
                            .upgrade()
                            .ok_or_else(call::Reason::unavailable)?;
                        if !directory.columns.fits(
                            &peer.columns,
                            [&writes.2.session],
                            !writes.2.calls.is_empty(),
                        ) {
                            return Err(call::Reason::budget());
                        }
                    }
                    Ok(writes)
                });
                let over_day = execution.over_day.get();
                // A busy source or conflicting source cuts require a fresh
                // evaluation. Leave the event ID available for retry.
                let mut prepared = match prepared {
                    _ if faulted => Ok((
                        EventOverlay::new(invocation(
                            self.generation,
                            message,
                            Disposition::Fault,
                            false,
                        )),
                        vec![],
                        Effects::default(),
                    )),
                    _ if !self.notes.busy_sources.borrow().is_empty()
                        || self.notes.awaits_image() =>
                    {
                        Err(ReasonClass::Unavailable)
                    }
                    // Such a refusal can depend on what the handler read, or on the
                    // instance that it sent the event to. A session whose bound hides
                    // the space is not told the reason (IDENT-17): the refusal is
                    // recorded, and its outcome is then undisclosed.
                    Err(reason)
                        if matches!(
                            reason.class(),
                            ReasonClass::Invalid | ReasonClass::NotFound
                        ) && peer.direct_read(&self).is_some() =>
                    {
                        Err(reason.class())
                    }
                    Err(reason) => Ok((
                        EventOverlay::new(invocation(
                            self.generation,
                            message,
                            Disposition::Refused {
                                reason: budget_reason(reason, over_day),
                            },
                            false,
                        )),
                        vec![],
                        Effects::default(),
                    )),
                    Ok(writes) => Ok(writes),
                };
                if prepared.is_ok()
                    && let Some((_, anchor)) = peer.verified.interaction
                    && let Some(bytes) = message.evidence.as_deref()
                    && let Ok(envelope) =
                        commonfabric_core_protocol::interaction::Signed::decode(bytes)
                {
                    let payload = envelope
                        .payload(anchor, None, commonfabric_core_identity::sha256)
                        .map_err(|_| binding::Error::Format("Invalid review payload"))?;
                    // A deleted owner can prevent current authorization entirely.
                    // Recover the signed delivery for audit only, before any paired setter.
                    let slice = execution.render_slice.take().or_else(|| {
                        if branch.is_some()
                            || !installed.plan.interface.reviewed_writers.contains(&handler)
                            || !crate::directory::gesture::recent(peer, message)
                        {
                            return None;
                        }
                        let (action, view) = crate::directory::gesture::challenge(peer, message)?;
                        let original = if execution.applied.is_some() {
                            self.applied_action(peer, message, Some(action.positions))?
                                .action?
                        } else {
                            self.original_action(
                                peer, instance, handler, &action, view, &installed,
                            )?
                        };
                        crate::directory::gesture::original_slice(peer, message, &original)
                    });
                    if let Some(outcome) = admit_review(
                        &mut queued,
                        &payload,
                        slice.as_deref().unwrap_or_default(),
                        paired.as_ref().map(|(e, _)| e.byte_len()),
                        signature,
                    ) {
                        release(&mut self.application)?;
                        return Ok((self, Some(outcome), None));
                    }
                }
                // A branch records the input. Only its merge sends calls.
                if branch.is_none()
                    && let Ok(prepared) = &mut prepared
                    && !prepared.2.calls.is_empty()
                {
                    calls::Dispatch::prepare(
                        self.generation,
                        calls::Sender {
                            writer: RuleWriter::new(actor, Some(peer)),
                            key: Some(did(&peer.session.session_signing_key)),
                            delegate: peer.creator_delegate(),
                            depth: 0,
                        },
                        target,
                        &queued,
                        (message.created_at_ms as i64, admitted_at_ms),
                        signed.as_ref(),
                        true,
                        prepared,
                    )?;
                }
                // Each admission consumes one ingress. Both writers replenish
                // the same reservation only after the durable decision.
                let mut session = super::SessionValues::default();
                let mut called = vec![];
                if let Ok((_, _, effects)) = &mut prepared {
                    session = std::mem::take(&mut effects.session);
                    called = std::mem::take(&mut effects.called);
                }
                if let Ok((_, _, effects)) = &prepared {
                    others.extend(effects.others().map(|(id, _)| *id));
                }
                #[cfg(test)]
                if let (Ok((overlay, ..)), Some(guard)) = (&mut prepared, settings.guard_event) {
                    guard(overlay);
                }
                let mut resume_rows = None;
                let creates_child = prepared
                    .as_ref()
                    .is_ok_and(|(_, _, effects)| !effects.children.is_empty());
                let (mut store, outcome, applied) = match (prepared, installed.branch.take()) {
                    (Err(class), _) => {
                        let outcome = self.before_admission(peer, class);
                        (self.core.into_store()?, outcome, false)
                    }
                    (Ok(_), Some(_)) if !peer.active() || peer.verified.live(now()).is_err() => {
                        (self.core.into_store()?, rejected(ReasonClass::ENDED), false)
                    }
                    (Ok((overlay, _, effects)), Some((view, image))) => {
                        let id = view.branch_id;
                        // Branch rows use the space's class numbers, including
                        // for uploads and the visibility of a new index entry.
                        if !effects.staged_labels.is_empty() {
                            let (mut store, resume) = self.core.pause_rows()?;
                            record_classes(&mut store, &effects.staged_labels)?;
                            if let Some(engine) = &mut self.engine {
                                engine.paused().replace_labels(LabelStore::open(&store)?);
                            }
                            self.core = resume(store)?;
                        }
                        // Contextual rows move into the branch log below. Session
                        // edits have already been removed from the overlay.
                        let writes_rows =
                            !overlay.upserts.is_empty() || !overlay.deletes.is_empty();
                        let mut decision = overlay.commit_decision.clone();
                        let provenance = peer.provenance();
                        let mut record =
                            |mut queued: QueuedEvent, mut overlay: EventOverlay| -> HostResult<_> {
                                // A refusal keeps the input for replay and has no
                                // contextual edits or candidate rows of its own.
                                let edits = match super::context::extract(
                                    self.core.store(),
                                    &installed.plan,
                                    &image.edits,
                                    &mut overlay,
                                ) {
                                    Ok(edits) => edits,
                                    Err(error) => return Ok(Err(AdminError::History(error))),
                                };
                                if ui.is_some() || !edits.is_empty() {
                                    queued.arguments.push(LoggedArgument {
                                        value: crate::persistence::encode(&edits)?,
                                        label: 0,
                                    });
                                }
                                let candidates = overlay
                                    .upserts
                                    .iter()
                                    .map(|(key, row)| (row.owner, key.relation.0, row.id))
                                    .collect::<Vec<_>>();
                                queued.arguments.push(LoggedArgument {
                                    value: crate::persistence::encode(&candidates)?,
                                    label: 0,
                                });
                                Ok(self.core.branch_event_with_signer(
                                    peer.session,
                                    id,
                                    queued,
                                    overlay,
                                    signed.clone(),
                                    provenance.clone(),
                                ))
                            };
                        let mut recorded = record(queued.clone(), overlay)?;
                        if let Err(error) = &recorded
                            && let Some(class) = unrecorded(error)
                        {
                            // The refusal can depend on what the handler read,
                            // so it is delivered like any outcome (CALL-15).
                            decision.refuse(if class.class() == ReasonClass::Budget {
                                RefusalReason::CommitPages
                            } else {
                                RefusalReason::Denied(class)
                            });
                            if !undisclosed(&decision) {
                                crate::auth::log_error("Refused event on a branch", error);
                            }
                            recorded = record(queued, EventOverlay::new(decision))?;
                        }
                        // Without the writes, only the branch can be at fault.
                        // The store can refuse a proposed overlay under live floors.
                        let decision = match recorded {
                            Ok(decision) => decision,
                            Err(error) => {
                                let reason = unrecorded(&error)
                                    .ok_or_else(|| format!("Branch commit failed: {error}"))?;
                                release(&mut self.application)?;
                                return Ok((self, Some(Outcome::rejected(reason)), None));
                            }
                        };
                        // An undisclosed receipt can represent a refusal. Only a
                        // committed event may install the tab's edits.
                        let applied = decision.applied();
                        let EventOutcome::Invocation { receipt, .. } = decision else {
                            return Err("Missing branch receipt".into());
                        };
                        changed = writes_rows && applied;
                        (self.core.into_store()?, Outcome::receipt(*receipt), applied)
                    }
                    (Ok(mut overlay), None) => {
                        if self.core.role(actor) == Some(Role::Sender) {
                            overlay.0.sender_limits = Some(settings.sender_limits());
                        }
                        let person = (actor, Some(peer));
                        // A paired edit commits even if the reviewed verb is refused.
                        // One scan after the batch sees both writes.
                        if let Some((source, edit)) = &mut paired {
                            staged_issues =
                                self.stage_issues(source, person, instance, &installed, edit)?;
                        } else if causes_rules(&overlay.0, &overlay.1, &overlay.2) {
                            staged_issues = self.stage_issues(
                                &queued,
                                person,
                                instance,
                                &installed,
                                &mut overlay.0,
                            )?;
                        }
                        for (target, plan) in overlay.2.others() {
                            if *target != instance {
                                let overlay = &mut overlay.0;
                                staged_issues |=
                                    self.stage_issues(&queued, person, *target, plan, overlay)?;
                            }
                        }
                        staged_issues |=
                            self.stage_created_issues(&queued, person, &overlay.2, &mut overlay.0)?;
                        let alters_members = !overlay.2.space_changes.is_empty();
                        let (mut store, resume) = self.core.pause_rows()?;
                        if !alters_members
                            && overlay.2.children.is_empty()
                            && overlay.2.removed_owners.is_empty()
                            && overlay.2.patterns.is_empty()
                        {
                            resume_rows = Some(resume);
                        }
                        let links_space = !overlay.2.external.is_empty();
                        let caller = Some(Caller {
                            peer,
                            message: Some(message),
                            generation: self.generation,
                            signed: signed.as_ref(),
                            replay: None,
                        });
                        let plan = Some(&**installed.plan);
                        // How much a handler wrote depends on what it read
                        // (LABEL-34). A caller who may not learn whether the
                        // event committed does not learn why it did not.
                        let consumes_claim = overlay
                            .0
                            .plane_records
                            .iter()
                            .any(|p| matches!(p, PlaneRecord::ConsumedClaim { .. }));
                        journal_guard = (consumes_claim || alters_members)
                            .then(|| {
                                crate::directory::restore::Journal::begin(
                                    &mut self.application.journal,
                                    &store,
                                )
                            })
                            .transpose()?;
                        let mut decision = overlay.0.commit_decision.clone();
                        // Opening a browser can advance the writer epoch
                        // after the setter warmed its directory session.
                        // Reuse that claim for one atomic edit and review.
                        if native && let Some(queue) = &mut self.engine {
                            self.application
                                .sequencing
                                .state
                                .get_or_insert_with(|| {
                                    SequencerState::unclaimed(BatchLimits::default())
                                })
                                .take_newer_epoch(queue.paused().sequencing());
                        }
                        let mut engine = if native {
                            Some(
                                self.engine
                                    .as_mut()
                                    .map(|e| e.writer())
                                    .or_else(|| self.application.space.get_mut().as_mut())
                                    .ok_or("Missing space engine")?,
                            )
                        } else {
                            None
                        };
                        let ingress = queued.ingress;
                        let (mut report, sent) = match commit_batch(
                            engine.as_deref_mut(),
                            paired.clone(),
                            &mut store,
                            &mut self.application.sequencing,
                            registry,
                            plan,
                            queued.clone(),
                            overlay,
                            caller,
                        ) {
                            // The store rolled the whole commit back. Only a
                            // labeled observation can carry the bound (CALL-29).
                            Err(binding::Error::WalBudgetExceeded) => {
                                decision.refuse(RefusalReason::CommitPages);
                                let refused = EventOverlay::new(decision);
                                commit_batch(
                                    engine,
                                    paired,
                                    &mut store,
                                    &mut self.application.sequencing,
                                    registry,
                                    plan,
                                    queued,
                                    (refused, vec![], Effects::default()),
                                    caller,
                                )?
                            }
                            report => report?,
                        };
                        if (consumes_claim || alters_members)
                            && report.outcomes.last().is_some_and(|(_, o)| o.applied())
                        {
                            crate::directory::restore::Journal::append(
                                &mut self.application.journal,
                                &store,
                                report.durable.batch,
                            )?;
                            let press = press_id(self.application.space_id, ingress);
                            self.application.pressed(&report.durable, &[press]);
                        }
                        waiting = sent;
                        if waiting.is_some() {
                            removed = report.removed.clone();
                        }
                        let mut outcomes = std::mem::take(&mut report.outcomes);
                        let Some((_, EventOutcome::Invocation { mut receipt, .. })) =
                            outcomes.pop()
                        else {
                            return Err("Missing application receipt".into());
                        };
                        self.application.pending |= !report.outbox.is_empty();
                        let applied = matches!(receipt.disposition, Disposition::Committed { .. });
                        changed = (alters_members && applied)
                            || !report.changed.is_empty()
                            || !report.parts.is_empty();
                        personal = resume_rows.is_some()
                            && !links_space
                            && others.iter().all(|&id| id == instance)
                            && !consumes_claim
                            && changes_one_person(&report, &installed.plan);
                        if applied && waiting.is_none() {
                            session_changed = !session.is_empty();
                            // The answer to a paired edit is read from the log,
                            // which does not keep this notice (CALL-31).
                            for (_, outcome) in &outcomes {
                                if let EventOutcome::Invocation { receipt: edit, .. } = outcome {
                                    receipt.not_kept.extend_from_slice(&edit.not_kept);
                                }
                            }
                            // The author's page gets the results of the calls too,
                            // also if it does not show the called instances.
                            let page = (instance, installed.hash);
                            let results = results(message, ui, page, std::mem::take(&mut called));
                            if !results.is_empty()
                                && self.application.receipts.always_shown(&store, message)?
                            {
                                let kept = Kept::new(message, page, results);
                                if branch.is_none() {
                                    self.application.keep_answer(peer, message, &kept);
                                }
                                returned = Some(kept.for_session(&peer.verified));
                            }
                            let edits = ui.map(|ui| ui.edits.borrow());
                            if session_changed
                                || returned.is_some()
                                || edits.as_ref().is_some_and(|edits| !edits.is_empty())
                            {
                                session_changed |= self.engine.is_some();
                                Self::leave_values(
                                    &mut self.engine,
                                    &self.application,
                                    peer,
                                    page,
                                    (report.durable.batch, None),
                                    (edits.as_deref(), returned.clone()),
                                    std::mem::take(&mut session),
                                )?;
                            }
                            if let Some((engine, ui)) = self.engine.as_mut().zip(ui) {
                                let page = (instance, installed.hash);
                                engine.carry(peer, page, &ui.named.take());
                            }
                        }
                        let outcome = Outcome::receipt(*receipt);
                        if editor && let Some(engine) = &mut self.engine {
                            engine.settle_edit(peer, message, &outcome);
                        }
                        origin = peer.verified.delivery_origin(message, applied);
                        let mut combine = std::collections::BTreeSet::from([peer.id]);
                        if changed && self.engine.is_some() {
                            combine.extend(self.subscribers.keys().copied());
                        }
                        let (store, deliveries) = Self::install_batch_for(
                            &mut self.engine,
                            &mut self.application,
                            store,
                            &report,
                            event_labels.take(),
                            combine,
                            origin,
                        )?;
                        frames = deliveries;
                        (store, outcome, applied)
                    }
                };
                if let Some(burst) = &burst_entry {
                    self.application.reserved()?.release(burst);
                }
                self.application.replenish(&mut store)?;
                if let Some(resume) = resume_rows {
                    self.core = resume(store)?;
                } else {
                    if creates_child {
                        self.application.plans.forget_roots();
                    }
                    self.core = SpaceInstance::open(store, settings.sender_role)?;
                    settings.configure(&mut self.core);
                }
                if let Some(sent) = &waiting {
                    let sequence = self.sent(sent);
                    session.columns.retain(|key, _| !removed.contains(&key.3));
                    let page = (instance, installed.hash);
                    let results = results(message, ui, page, called);
                    let edits = (ui.is_some() || !session.is_empty() || !results.is_empty())
                        .then(|| calls::Edits::new(ui, controls, page, message, results, session));
                    let notices = match &outcome {
                        Outcome::Receipt(receipt) => receipt.not_kept.clone(),
                        _ => vec![],
                    };
                    self.wait_for_answers(peer, message, sequence, edits, opened, notices)?;
                } else if applied && let (Some(ui), Some(controls)) = (ui, controls) {
                    let edits = ui.edits.take();
                    session_changed |= !edits.is_empty() || returned.is_some();
                    controls.lock().expect("live controls").write(edits, None);
                    left = returned.map(|kept| (controls, kept));
                }
                outcome
            }
        };
        // An event that has to come again keeps its count.
        if let Some(attempt) = attempt
            && matches!(outcome, Outcome::Receipt(_) | Outcome::Opened(..))
        {
            attempt.finish();
        }
        let mut ended = Vec::new();
        let membership = self.core.membership_position() > previous_members || self.core.deleted();
        if membership {
            self =
                self.after_membership(peer, settings, previous_members, &mut frames, &mut ended)?;
        }
        // The event can have changed the people of a role.
        if changed
            && super::inputs::uses_roles(&installed.plan)
            && let Some(present) = self.instance_plan(peer, instance, branch)
        {
            self = self.prepare_actor(actor, instance, &present, settings)?;
        }
        if staged_issues && frames.is_empty() {
            let issued;
            (self, issued) = self.drain_issues(Some(peer), settings)?;
            changed |= issued;
            personal &= !issued;
            if issued {
                origin = DeliveryOrigin::Other;
            }
        }
        // The events of rules publish before this outcome, and the browser uses
        // the values only in the frame with the outcome.
        if let Some((controls, kept)) = left {
            // An embedded instance has no mount of its own that lasts.
            let _ = self.give_back(peer, &kept, Some(&controls))
                || branch.is_none() && self.give_back(peer, &kept, None);
        }
        let waiting = waiting.is_some();
        if !waiting {
            self.application
                .filter_receipt(self.core.store(), peer, message, &mut outcome)?;
            self.name_lost_fields(peer, &mut outcome)?;
            if opened {
                self.open_reply(peer, &mut outcome);
            }
        }
        // A called instance can have a page of its own in this session.
        let publication = if !ended.is_empty() {
            Some(Publication::DepartedWithWrites(peer.id, ended))
        } else if membership {
            Some(Publication::Merge)
        } else if changed || (session_changed && !others.is_empty()) {
            let person = personal.then_some(actor);
            Some(Publication::Application(instance, others, origin, person))
        } else if session_changed {
            Some(Publication::Session(instance, origin))
        } else {
            None
        };
        if let Some(previous) = journal_guard {
            crate::directory::restore::Journal::complete(&mut self.application.journal, previous);
        }
        // CLIENT-16 keeps the author's reply with this batch even when
        // follow-up issues advance the same Engine subscription again.
        if frames.is_empty() {
            return Ok((self, (!waiting).then_some(outcome), publication));
        }
        let event = crate::protocol::EventOutcome {
            client_event_id: message.client_event_id.clone(),
            kind: outcome,
        };
        let replies = self
            .paired_reply(peer, message)?
            .into_iter()
            .chain((!waiting).then_some(event))
            .map(|outcome| (peer, outcome));
        self.release_frames(
            replies,
            frames,
            publication.is_some(),
            branch,
            publication.unwrap_or(Publication::Private),
        )?;
        if staged_issues {
            let issued;
            (self, issued) = self.drain_issues(Some(peer), settings)?;
            if issued {
                return Ok((
                    self,
                    None,
                    Some(Publication::Application(
                        instance,
                        vec![],
                        DeliveryOrigin::Other,
                        None,
                    )),
                ));
            }
        }
        Ok((self, None, None))
    }

    /// Delivers the sealed edit before the reviewed outcome in the frame
    /// containing both writers' deltas.
    pub(in crate::directory) fn paired_reply(
        &mut self,
        peer: &Peer,
        message: &EventMessage,
    ) -> HostResult<Option<crate::protocol::EventOutcome>> {
        let Some(edit) = peer.verified.paired(message) else {
            return Ok(None);
        };
        let target = EventTarget {
            instance: edit.instance.as_slice().try_into()?,
            handler: edit.handler,
            owning_row: None,
        };
        let Some(receipt) = self.core.store().space_receipt(
            peer.session.principal,
            target,
            &edit.client_event_id,
        )?
        else {
            return Ok(None);
        };
        let mut kind = Outcome::receipt(receipt);
        self.filter_receipt(peer, &edit, &mut kind)?;
        Ok(Some(crate::protocol::EventOutcome {
            client_event_id: edit.client_event_id,
            kind,
        }))
    }

    /// Names the fields whose value the event lost, for a session that may
    /// fetch the source with these names now (LABEL-96). Any other session
    /// learns only that a value is not kept (CALL-31).
    fn name_lost_fields(&self, peer: &Peer, outcome: &mut Outcome) -> HostResult<()> {
        let Outcome::Receipt(receipt) = outcome else {
            return Ok(());
        };
        let mut locks = BTreeMap::new();
        for lost in &mut receipt.not_kept {
            let NotKept::Field {
                plan,
                relation,
                field,
                ..
            } = *lost
            else {
                continue;
            };
            let lock =
                match locks.entry(plan) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        let hash = PlanHash(plan);
                        let bytes = match self.source_revision(peer, hash)? {
                            Some(saved) if saved.bundle_id.is_some() => {
                                self.core.instance_lock(saved.lineage, saved.plan_hash)?
                            }
                            _ => None,
                        };
                        e.insert(bytes.and_then(|bytes| {
                            PlanLock::parse(std::str::from_utf8(&bytes).ok()?).ok()
                        }))
                    }
                };
            let name = lock
                .as_ref()
                .and_then(|lock| layout::own_name(lock, RelationId(relation), FieldId(field)));
            *lost = name.map_or(NotKept::Unnamed, |name| NotKept::Named(name.into()));
        }
        Ok(())
    }

    fn open_reply(&self, peer: &Peer, outcome: &mut Outcome) {
        if let Outcome::Receipt(receipt) = outcome
            && let Disposition::Committed {
                result: call::Shown::Value(call::Value::Ref(id)),
                ..
            } = &receipt.disposition
        {
            if let Some(address) = self.link_address(peer, *id, &mut Default::default()) {
                *outcome = Outcome::Opened(receipt.clone(), address);
            } else if let Disposition::Committed { result, .. } = &mut receipt.disposition {
                *result = call::Shown::Withheld;
                receipt.observation = None;
            }
        }
    }

    /// Resolves a predicted row in the receipt of the press that created it. The
    /// same person sent that press, perhaps before the session reconnected.
    fn resolve_dependencies(
        &self,
        peer: &Peer,
        message: &mut EventMessage,
    ) -> Result<(), ReasonClass> {
        use commonfabric_core_abi::{Core, NewRows};
        let own = message.instance.as_slice().try_into();
        let own = own.map_err(|_| ReasonClass::Invalid)?;
        let mut created = NewRows::default();
        let mut seen = std::collections::BTreeSet::new();
        for id in &message.dependencies {
            if id == &message.client_event_id || !seen.insert(id) {
                return Err(ReasonClass::Dependency);
            }
            let Some((instance, mut receipt)) = self
                .core
                .store()
                .predecessor(peer.session.principal, own, id)
                .map_err(|_| ReasonClass::Unavailable)?
            else {
                return Err(ReasonClass::Dependency);
            };
            // Two allocations at the same place stay ambiguous even if the
            // caller can now see only one of them.
            if let Disposition::Committed { minted, .. } = &mut receipt.disposition {
                let mut places = std::collections::BTreeMap::new();
                for row in minted.iter() {
                    if let Some(place) = row.place {
                        *places.entry((row.site, place)).or_insert(0usize) += 1;
                    }
                }
                minted.retain(|row| {
                    row.place
                        .is_some_and(|place| places[&(row.site, place)] == 1)
                });
            }
            self.application
                .receipts
                .deliver_in(
                    self.core.store(),
                    &peer.verified,
                    instance,
                    &mut receipt,
                    Some(&self.application.plans),
                )
                .map_err(|_| ReasonClass::Unavailable)?;
            let Disposition::Committed { minted, .. } = receipt.disposition else {
                return Err(ReasonClass::Dependency);
            };
            // The receipt shows these rows to the session, as its delivery does.
            let mut ids = peer.ids.lock().unwrap();
            for row in &minted {
                ids.sent(self.core.space_id(), row.id);
            }
            drop(ids);
            created.insert(id, minted);
        }
        let invalid = || {
            if created.missed() {
                ReasonClass::Evidence
            } else {
                ReasonClass::Invalid
            }
        };
        if let Some(row) = &mut message.owning_row
            && row.len() != 32
        {
            let cause = Core::allocation_cause(row).ok_or(ReasonClass::Invalid)?;
            *row = created.get(&cause).ok_or_else(invalid)?.to_vec();
        }
        (message.arguments, message.session_values) =
            Core::resolve_rows(&message.arguments, &message.session_values, &created)
                .ok_or_else(invalid)?;
        Ok(())
    }

    fn resolve_arguments(
        &self,
        peer: &Peer,
        m: &EventMessage,
        p: &InstancePlan,
        handler: HandlerId,
        page: PlanHash,
    ) -> Result<EventMessage, ReasonClass> {
        let mut message = m.clone();
        if !m.dependencies.is_empty() {
            self.resolve_dependencies(peer, &mut message)?;
        }
        message.plan = Some(p.hash.0);
        if m.arguments.is_empty() {
            return Err(ReasonClass::Invalid);
        }
        if p.branch.is_some() {
            crate::resolve::checked_event_arguments(&m.arguments)?;
            return Ok(message);
        }
        self.admit_images(peer, &message, p, handler)?;
        let store = self.core.store();
        let roles = SpaceRoles::new(store.members());
        let resolver = crate::resolve::Resolver {
            verified: Some(&peer.verified),
            authority: &peer.authority,
            space: self.core.space_id(),
            actor: peer.session.principal,
            roles: &roles,
        };
        let ids = peer.ids.lock().unwrap();
        message.handler = handler.0;
        let installed = !ids.contains(
            resolver.space,
            m.instance
                .as_slice()
                .try_into()
                .map_err(|_| ReasonClass::Invalid)?,
        );
        let input = resolver.checked_arguments(
            store,
            &ids,
            &message,
            installed,
            Some((page, p.hash, &p.plan)),
        )?;
        drop(ids);
        let Value::Record(fields) = &*input.value else {
            return Err(ReasonClass::Invalid);
        };
        // Store permanent row IDs even if the caller used a mutable name.
        message.arguments = encode_resolved(fields).map_err(|_| ReasonClass::Invalid)?;
        message.handler = m.handler;
        Ok(message)
    }

    /// Whether an earlier attempt of the event has an outcome, which every
    /// later attempt gets.
    pub(in crate::directory) fn settled_event(
        &self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
    ) -> HostResult<bool> {
        let actor = peer.session.principal;
        let Some(target) = crate::queue::event_target(m) else {
            return Ok(false);
        };
        Ok(match branch {
            Some(id) => {
                let receipt = self
                    .core
                    .branch_receipt(actor, id, target, &m.client_event_id);
                match receipt {
                    Ok(receipt) => receipt.is_some(),
                    Err(AdminError::Store(e) | AdminError::History(HistoryError::Store(e))) => {
                        return Err(e.into());
                    }
                    // A branch that this person cannot use holds no outcome.
                    Err(_) => false,
                }
            }
            None => {
                let store = self.core.store();
                let receipt = store.space_receipt(actor, target, &m.client_event_id)?;
                receipt.is_some()
            }
        })
    }

    /// Returns the outcome of an event that stopped before its admission.
    /// Both retry keys are still available then, so the client can send the
    /// event again, and `busy` asks it to. Only an admitted invocation can
    /// record an unavailable refusal.
    ///
    /// Sending it again soon helps while a source is in use. While a source
    /// cannot be opened, it helps after the host has tried again (SERVER-65).
    /// It does not help where this host cannot serve the source, or where no
    /// source is in use, as for an argument that names an instance whose plan
    /// does not decode (LIFE-98). The host has already waited for an image that
    /// is missing (XSPACE-66).
    pub(in crate::directory) fn before_admission(
        &self,
        peer: &Peer,
        class: ReasonClass,
    ) -> Outcome {
        match call::Reason::from_class(class) {
            Some(reason) => self.before_admission_reason(peer, reason),
            None => Outcome::Fault,
        }
    }

    fn before_admission_reason(&self, peer: &Peer, reason: call::Reason) -> Outcome {
        let directory = self.application.directory.upgrade();
        let sources = self.notes.busy_sources.borrow();
        let return_soon = || {
            directory.as_ref().is_none_or(|directory| {
                !sources.is_empty() && sources.iter().all(|&space| directory.returns(space))
            })
        };
        if reason.class() == ReasonClass::Unavailable && !self.notes.awaits_image() && return_soon()
        {
            // The event needs all of its sources, so the longest delay counts.
            let soon = peer.limits.retry_after_ms;
            let closed = |&space| directory.as_ref()?.fenced_for_ms(space);
            let delays = sources.iter().map(|space| closed(space).unwrap_or(soon));
            Outcome::Busy {
                retry_after_ms: delays.max().unwrap_or(soon),
            }
        } else {
            Outcome::rejected(reason)
        }
    }

    /// Lets the session name each remote instance in the arguments that an
    /// image shows it. Unlike a local instance, a remote one can reach the
    /// session through an address that no view here delivered.
    fn admit_images(
        &self,
        peer: &Peer,
        m: &EventMessage,
        p: &InstancePlan,
        handler: HandlerId,
    ) -> Result<(), ReasonClass> {
        let directory = self.application.directory.upgrade();
        let Some(directory) = directory.filter(|d| d.remote.connected()) else {
            return Ok(());
        };
        let public = commonfabric_core_kernel::LabelDictionary::new().public();
        let mut argument = commonfabric_core_abi::Core::pending_arguments(&m.arguments, &public)
            .ok_or(ReasonClass::Invalid)?;
        let mut edges = Default::default();
        let mut external = BTreeMap::new();
        let ty = p.plan.handlers.get(&handler).ok_or(ReasonClass::NotFound)?;
        super::inputs::instance_arguments(
            &p.plan,
            ty.argument_row_type,
            &mut argument,
            &mut edges,
            &mut external,
            false,
        )
        .ok_or(ReasonClass::Invalid)?;
        let reader = p.plan.verified();
        for (handle, interface) in edges {
            let Some(&target) = external.get(&handle) else {
                continue;
            };
            let instance = *target.instance.as_bytes();
            if !directory.elsewhere(target.space)
                || peer.ids.lock().unwrap().contains(target.space, instance)
            {
                continue;
            }
            if self
                .argument_image(&directory, peer, &reader, interface, target)?
                .is_some()
            {
                peer.ids.lock().unwrap().sent(target.space, instance);
            }
        }
        if self.notes.awaits_image() {
            return Err(ReasonClass::Unavailable);
        }
        Ok(())
    }

    pub(in crate::directory) fn filter_receipt(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        outcome: &mut Outcome,
    ) -> HostResult<()> {
        if let Outcome::Receipt(receipt) = outcome {
            m.outcome_target().ok_or("Invalid invocation site")?;
            self.application.receipts.deliver_in(
                self.core.store(),
                &peer.verified,
                m.instance.as_slice().try_into()?,
                receipt,
                None,
            )?;
        }
        Ok(())
    }
    fn authorize(
        &self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
    ) -> Result<([u8; 32], InstancePlan, HandlerId, Role), ReasonClass> {
        let nothing = ReasonClass::NotFound;
        let instance = m.instance.as_slice().try_into().map_err(|_| nothing)?;
        let installed = self.instance_plan(peer, instance, branch).ok_or(nothing)?;
        let bound = HandlerId(m.handler);
        if peer.engine
            && !peer.verified.calls_export(m)
            && (branch.is_some()
                || crate::exec_core::is_refresh(m)
                || m.plan.is_some() && installed.plan.interface.reviewed_writers.contains(&bound)
                || !installed
                    .plan
                    .interface
                    .verbs
                    .contains_key(&VerbId(m.handler))
                    && installed.plan.handlers.get(&bound).is_some_and(|h| h.bound))
        {
            return self
                .authorize_mount(peer, m, branch, instance, installed)
                .ok_or(nothing);
        }
        let (handler, required) = self.verb_access(peer, m.handler, &installed.plan)?;
        Ok((instance, installed, handler, required))
    }

    /// Actions require a live presentation. Only a review consumes the
    /// controls, and that lookup selects a particular view.
    pub(in crate::directory) fn has_presentation(
        &self,
        peer: &Peer,
        branch: u64,
        instance: SpaceId,
        installed: &InstancePlan,
    ) -> bool {
        crate::http::root_view(&installed.plan)
            .into_iter()
            .chain(installed.plan.interface.presentations.keys().copied())
            .any(|view| {
                self.mounted_controls(peer, branch, instance, installed.hash, view)
                    .is_some()
            })
    }

    /// [`verb_access`] for a session that this space serves.
    fn verb_access(
        &self,
        peer: &Peer,
        handler: u32,
        plan: &ExecutablePlan,
    ) -> Result<(HandlerId, Role), ReasonClass> {
        let members = self.core.store().members();
        verb_access(peer, handler, plan, members, Some(&self.core))
    }

    /// Checks a bound action without interpreting a colliding verb number.
    fn authorize_mount(
        &self,
        peer: &Peer,
        message: &EventMessage,
        branch: Option<u64>,
        instance: SpaceId,
        mut installed: InstancePlan,
    ) -> Option<(SpaceId, InstancePlan, HandlerId, Role)> {
        if !peer.engine
            || !peer.verified.unrestricted()
            || peer.session.acts_for
            || message.plan != Some(installed.hash.0)
        {
            return None;
        }
        let refresh = crate::exec_core::is_refresh(message);
        let unseen = !self.has_presentation(peer, branch.unwrap_or(0), instance, &installed);
        // Only a page has values to refresh. An edit names an editor that the
        // session's page shows, which [`Self::prepare_edit`] checks.
        if unseen && (branch.is_some() || refresh) {
            return None;
        }
        let ui = Ui::load(self.core.store(), &installed.plan, installed.hash, instance)?;
        installed.ui = Some(Ui { unseen, ..ui });
        let handler = HandlerId(message.handler);
        if message.handler == EDIT && branch.is_none() {
            return Some((instance, installed, handler, Role::Reader));
        }
        if !refresh {
            let definition = installed.plan.handlers.get(&handler)?;
            // Whoever may call a verb may name the handler that it exports.
            match definition.exported_verb {
                _ if definition.bound => {}
                Some(verb) => {
                    self.verb_access(peer, verb.0, &installed.plan).ok()?;
                }
                None => return None,
            }
        }
        let required = if branch.is_some() {
            Role::Owner
        } else {
            verb_role(&installed.plan, handler)
                .unwrap_or(Role::Reader)
                .max(Role::Reader)
        };
        Some((instance, installed, handler, required))
    }
}

/// Writes the typed input record after name resolution. Projection values
/// use different tags for principals, references and optional values.
fn encode_resolved(fields: &BTreeMap<u32, Datum>) -> commonfabric_core_protocol::Result<Vec<u8>> {
    use commonfabric_core_exec::{Reference, RowKey};
    use commonfabric_core_protocol::{
        Error, Result,
        payload::{blob_out, count, write_file},
        wire::Writer,
    };
    fn row(w: &mut Writer, r: &RowKey) -> Result<()> {
        w.byte(10)?;
        w.u32(r.relation.0)?;
        w.bytes(r.id.as_bytes())
    }
    fn record(w: &mut Writer, fields: &BTreeMap<u32, Datum>, depth: usize) -> Result<()> {
        count(w, fields.len())?;
        for (id, v) in fields {
            w.u32(*id)?;
            value(w, &v.value, depth)?;
        }
        Ok(())
    }
    fn value(w: &mut Writer, v: &Value, depth: usize) -> Result<()> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        let child = |w: &mut Writer, d: &Datum| value(w, &d.value, depth + 1);
        match v {
            Value::Undefined => w.byte(0),
            Value::Bool(b) => w.bytes(&[1, u8::from(*b)]),
            Value::Int(i) | Value::Time(i) | Value::Date(i) => {
                w.byte(match v {
                    Value::Int(_) => 2,
                    Value::Time(_) => 14,
                    _ => 15,
                })?;
                w.bytes(&i.to_le_bytes())
            }
            Value::Number(n) => {
                w.byte(3)?;
                w.u64(n.bits())
            }
            Value::Text(t) | Value::Principal(t) => {
                w.byte(if matches!(v, Value::Text(_)) { 4 } else { 23 })?;
                w.text(&t.to_utf16())
            }
            Value::Bytes(b) | Value::Opaque(b) => {
                w.byte(if matches!(v, Value::Bytes(_)) { 5 } else { 24 })?;
                blob_out(w, &b.0)
            }
            Value::Null => w.byte(6),
            Value::Enum(n) => {
                w.byte(7)?;
                w.u32(*n)
            }
            Value::Array(items) | Value::Set(items) => {
                w.byte(if matches!(v, Value::Array(_)) { 8 } else { 25 })?;
                count(w, items.len())?;
                for item in items {
                    child(w, item)?;
                }
                Ok(())
            }
            Value::Record(fields) => {
                w.byte(9)?;
                record(w, fields, depth + 1)
            }
            Value::Reference(Reference::Row(r)) => row(w, r),
            Value::Reference(Reference::Field {
                row: r,
                field,
                writable,
            }) => {
                w.byte(21)?;
                row(w, r)?;
                w.u32(field.0)?;
                w.byte(u8::from(*writable))
            }
            Value::Reference(Reference::Handle(id)) => {
                w.byte(22)?;
                w.bytes(id.as_bytes())
            }
            Value::Reference(Reference::ExternalInstance(t)) => {
                w.byte(29)?;
                w.bytes(&t.0)?;
                w.bytes(t.1.as_bytes())
            }
            Value::Union { tag, payload } => {
                w.byte(12)?;
                w.u32(*tag)?;
                child(w, payload)
            }
            Value::Decimal { coefficient, scale } => {
                w.byte(13)?;
                w.bytes(&coefficient.to_le_bytes())?;
                w.u32(*scale)
            }
            Value::Map(items) => {
                w.byte(16)?;
                count(w, items.len())?;
                for (k, v) in items {
                    child(w, k)?;
                    child(w, v)?;
                }
                Ok(())
            }
            Value::Some(d) => {
                w.byte(26)?;
                child(w, d)
            }
            Value::Upload(input) => {
                w.byte(28)?;
                write_file(w, &input.0)?;
                blob_out(w, &input.1)
            }
            _ => Err(Error::Arguments),
        }
    }
    let mut w = Writer::payload();
    record(&mut w, fields, 0)?;
    Ok(w.finish())
}

#[test]
fn resolved_input_bytes_match_the_browser_record() {
    let label = commonfabric_core_kernel::LabelDictionary::new().public();
    let datum = |v| Datum::new(v, label.clone());
    let event = client::Event {
        subscription: 0,
        id: vec![3; 32],
        space: vec![1; 32],
        instance: vec![2; 32],
        plan: PlanHash([1; 32]),
        handler: HandlerId(1),
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        spare_values: Default::default(),
        created_at: 1.,
        owning_row: None,
        provenance: Default::default(),
        dependencies: vec![],
        arguments: [
            (
                0,
                datum(Value::Record(
                    [(1, datum(Value::Text("title".into())))].into(),
                )),
            ),
            (
                1,
                datum(Value::Reference(commonfabric_core_exec::Reference::Row(
                    commonfabric_core_exec::RowKey {
                        relation: RelationId(3),
                        id: commonfabric_core_ir::identity::Id::from_bytes([8; 32]),
                    },
                ))),
            ),
            (2, datum(Value::Set(vec![datum(Value::Int(7))]))),
        ]
        .into(),
    };
    let wire = commonfabric_core_abi::Core::encode_event(&event).unwrap();
    let crate::protocol::ClientMessage::Event(decoded) =
        crate::protocol::ClientMessage::decode(&wire).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        encode_resolved(&event.arguments).unwrap(),
        decoded.arguments
    );
}

impl ExecSpaceCore {
    /// Keeps the signed wire target for claims, receipts, and retries.
    /// A mounted handler and an exported verb can share a number while
    /// naming different operations.
    pub(in crate::directory) fn dispatch_invocation(
        live: Live,
        peer: &Peer,
        message: &EventMessage,
        (invocation, plan): (crate::directory::engine::Invocation, Option<InstancePlan>),
        policy: &CreationPolicy,
        registry: &Registry,
    ) -> HostResult<(Live, Option<Outcome>, Option<Publication>)> {
        use crate::directory::engine::Invocation;
        let instance = message.instance.as_slice().try_into()?;
        let Some(installed) = plan.or_else(|| live.instance_plan(peer, instance, None)) else {
            if live.withheld(peer, instance, None).is_none() {
                return Ok((live, Some(rejected(ReasonClass::NotFound)), None));
            }
            return live.settled(peer, message, rejected(ReasonClass::Unavailable));
        };
        let mut refusal = rejected(ReasonClass::NotFound);
        let mut application = None;
        let target = match invocation {
            Invocation::Action => {
                // A press of an earlier plan needs a new view before the
                // browser can choose a handler in the current plan.
                if message.plan.is_some_and(|hash| hash != installed.hash.0) {
                    if !peer.engine || !peer.verified.unrestricted() || peer.session.acts_for {
                        None
                    } else if let Some(applied) = live.applied_action(peer, message, None) {
                        let handler = HandlerId(message.handler);
                        let required = verb_role(&applied.plan, handler)
                            .unwrap_or(Role::Reader)
                            .max(Role::Reader);
                        let mut child = installed;
                        child.hash = applied.plan.verified().hash();
                        child.plan = applied.plan.clone();
                        child.lock = None;
                        child.ui = Some(Ui::default());
                        application = Some(Box::new(applied));
                        Some((instance, child, handler, required))
                    } else {
                        refusal = if super::super::engine::applied_control(message).is_some() {
                            rejected(review_failure(peer, message))
                        } else {
                            Outcome::PlanChanged
                        };
                        None
                    }
                } else {
                    live.authorize_mount(peer, message, None, instance, installed)
                }
            }
            Invocation::Export(verb) => match live.verb_access(peer, verb.0, &installed.plan) {
                Ok((handler, required)) => Some((instance, installed, handler, required)),
                Err(class) => {
                    refusal = rejected(class);
                    None
                }
            },
        };
        let Some(target) = target else {
            return live.settled(peer, message, refusal);
        };
        live.invoke_application(
            peer,
            message,
            policy,
            registry,
            None,
            target,
            true,
            application,
        )
    }
}

impl Live {
    /// STORE-15. An event that settled under an earlier plan or mount keeps
    /// its outcome, although neither would admit it again.
    fn settled(
        mut self,
        peer: &Peer,
        message: &EventMessage,
        mut outcome: Outcome,
    ) -> HostResult<(Self, Option<Outcome>, Option<Publication>)> {
        // One whose call still waits for another space gets that outcome.
        if self.await_call(peer, message, false)? {
            return Ok((self, None, None));
        }
        let key = Retry::from_message(peer.session.principal, message);
        if let Some(key) = key
            && let SettledState::Found(receipt) =
                self.application
                    .receipts
                    .query_in(self.core.store(), key, &peer.verified)?
        {
            outcome = Outcome::Receipt(Box::new(receipt));
        }
        Ok((self, Some(outcome), None))
    }
}

/// Who asks a system pattern for a verb.
struct Acting {
    principal: PrincipalId,
    role: Option<Role>,
    /// Whether an agent acts for the person.
    delegated: bool,
}

/// What the press of `message` changed in its tab: the values of its own page, and
/// those of each instance whose verbs it `called`.
fn results(
    message: &EventMessage,
    ui: Option<&super::bindings::Ui>,
    (instance, hash): (SpaceId, PlanHash),
    called: Vec<super::compose::Called>,
) -> Vec<client::SessionResult> {
    let result = |called, plan, changes| client::SessionResult {
        event: message.client_event_id.clone(),
        called,
        plan,
        changes,
    };
    let own = ui.and_then(|ui| ui.returned.take());
    // It names its instance if a verb that the event called changed the tab here.
    let own = own.map(|changes: client::TabChanges| {
        let given = !changes.given.is_empty();
        result(given.then_some(instance), hash, changes)
    });
    let called = called.into_iter();
    let called = called.map(|c| result(Some(c.instance), c.plan, c.changes));
    own.into_iter().chain(called).collect()
}

/// A receipt alone cannot start a rule. An answer from a service has a
/// separate path because its transaction writes the answer itself.
fn causes_rules(overlay: &EventOverlay, requests: &[OutboxRequest], effects: &Effects) -> bool {
    !overlay.upserts.is_empty()
        || !overlay.deletes.is_empty()
        || !overlay.personal_columns.is_empty()
        || !overlay.parts.is_empty()
        || !requests.is_empty()
        || effects.editor.is_some()
        || !effects.children.is_empty()
}

/// Returns the handler of a verb and the role that it needs, if the access that
/// the session was given covers the verb.
fn verb_access(
    peer: &Peer,
    handler: u32,
    plan: &ExecutablePlan,
    members: &Members,
    core: Option<&SpaceInstance>,
) -> Result<(HandlerId, Role), ReasonClass> {
    let verb = VerbId(handler);
    let handler = plan
        .interface
        .verbs
        .get(&verb)
        .map(|export| export.handler)
        .filter(|id| {
            plan.handlers
                .get(id)
                .is_some_and(|def| def.exported_verb == Some(verb))
        })
        .ok_or(ReasonClass::NotFound)?;
    if !crate::directory::follow::permits(core, &peer.verified, plan, verb) {
        // Only a session that can read learns which verbs there are (DATA-61).
        let members = SpaceRoles::new(members);
        let reads = roles::role(peer.session.principal, &members)
            .is_some_and(|role| role.min(peer.verified.cap()).can_read())
            && peer.verified.admits_space(&members);
        return Err(if reads {
            ReasonClass::SCOPE
        } else {
            ReasonClass::NotFound
        });
    }
    Ok((handler, verb_role(plan, handler).unwrap_or(Role::Reader)))
}

/// Tells requests of one event apart when an effect of another instance, which
/// can run the same pattern, enqueues them in the same event.
fn handler_site(instance: [u8; 32], effect: EffectId) -> SiteId {
    let mut bytes = b"cf.handler-site.v1\0".to_vec();
    bytes.extend(instance);
    bytes.extend(effect.0.to_be_bytes());
    SiteId(commonfabric_core_ir::bundle::content_hash(&bytes))
}

/// The tab's values of other instances that an event brings.
fn carried_values(
    carried: &mut columns::Carried,
) -> impl Iterator<Item = &mut commonfabric_core_exec::Datum> {
    let lists = carried
        .called
        .values_mut()
        .flat_map(|lists| lists.values_mut());
    let listed = lists
        .flatten()
        .flatten()
        .flat_map(|row| row.fields.values_mut());
    carried.fields.values_mut().chain(listed)
}

impl Execution<'_> {
    /// The service with this name, if it takes requests from this space.
    /// The commit checks the recipient again.
    fn service<'a>(&self, registry: &'a Registry, name: &Text) -> Result<Service<'a>, ReasonClass> {
        let serves = |service: &Service<'_>| {
            self.core.is_none_or(|core| {
                let roles = SpaceRoles::new(core.store().members());
                service.spec.serves(&roles)
            })
        };
        match registry.service(name) {
            Some(service) if serves(&service) => return Ok(service),
            Some(_) => note_refusal(
                &String::from_utf8_lossy(name.index_key()),
                "it takes requests only from a space that everybody may read",
            ),
            // An unregistered name comes from the pattern and can be private.
            None => note("Refused a request because the server has no such service".into()),
        }
        Err(ReasonClass::Unsupported(Unsupported::Service))
    }

    pub(super) fn run(
        &self,
        input: Input<'_>,
        installed: &InstancePlan,
        instance: [u8; 32],
        handler: HandlerId,
        event: &QueuedEvent,
        registry: &Registry,
    ) -> Result<Prepared, call::Reason> {
        let time = event.admitted_at_seconds();
        binding::Reader::with_snapshot(self.reader, time, || {
            // A rule's logical time can be ahead of the clock. Both reads
            // must give its requests the same expiry.
            let request_time = now() as i64;
            let prepare = |execution: &Self, full| {
                execution.prepare(
                    input,
                    installed,
                    instance,
                    handler,
                    event,
                    registry,
                    full,
                    request_time,
                    None,
                    None,
                )
            };
            if !super::cursor::check_loads() {
                return prepare(self, false);
            }
            let _sources = super::compose::CheckedSources::new(self.notes);
            let edits = installed.ui.as_ref().map(|ui| &ui.edits);
            let initial = edits.map(|e| e.borrow().clone());
            // Earlier rules in the turn can have asked for other spaces.
            let earlier = self.notes.remote_dependencies.take();
            let selected = prepare(self, false);
            let mut asked = self.notes.remote_dependencies.borrow().clone();
            self.notes.remote_dependencies.borrow_mut().extend(earlier);
            asked.extend(&*self.notes.busy_sources.borrow());
            if !self.notes.comparable(&asked) {
                return selected;
            }
            let proposed = edits.zip(initial).map(|(e, start)| e.replace(start));
            // Only the selected read supplies the gesture evidence and the
            // label of a rule's refusal, even when we cannot compare the two.
            let reference = Self {
                fresh: self.fresh.clone(),
                event_labels: None,
                over_rate: Default::default(),
                over_day: Default::default(),
                // Rebuild the same application for the independent full read.
                applied: self.applied.as_ref().map(|_| Box::default()),
                render_slice: Default::default(),
                used: Default::default(),
                capture: self.capture.clone(),
                ..*self
            };
            let whole = prepare(&reference, true);
            let comparable = self.notes.comparable(&asked);
            if let Some((edits, proposed)) = edits.zip(proposed) {
                let complete = edits.replace(proposed);
                if comparable {
                    assert_eq!(*edits.borrow(), complete, "CF_CHECK_LOADS: session edits");
                }
            }
            if !comparable {
                return selected;
            }
            match (&selected, &whole) {
                (Ok((changes, requests, effects)), Ok((all, other, extras))) => {
                    assert_eq!(
                        changes, all,
                        "CF_CHECK_LOADS: handler {handler:?} changes and receipt"
                    );
                    assert_eq!(
                        requests, other,
                        "CF_CHECK_LOADS: handler {handler:?} requests"
                    );
                    assert!(
                        effects.same_changes(extras),
                        "CF_CHECK_LOADS: handler {handler:?} effects"
                    );
                }
                _ => assert_eq!(
                    selected.as_ref().err(),
                    whole.as_ref().err(),
                    "CF_CHECK_LOADS: handler {handler:?} refusal"
                ),
            }
            selected
        })
        .unwrap_or_else(|error| {
            eprintln!("Cannot read the event snapshot: {error}");
            Ok(self.declined(input, Disposition::Fault))
        })
    }

    fn declined(&self, input: Input<'_>, d: Disposition) -> Prepared {
        let effects = Effects::default();
        let outcome = match input {
            Input::Edit(_, m) | Input::Verb(_, m, ..) => invocation(self.generation, m, d, false),
            Input::Call(call) => calls::receipt(self.generation, call.key, d, false),
            Input::Response(_) | Input::Member(..) | Input::Demand(..) | Input::Issue(..) => {
                EventOutcome::Refused(match d {
                    Disposition::Refused { reason } => RefusalReason::Denied(reason),
                    Disposition::Undisclosed => RefusalReason::Undisclosed,
                    Disposition::PlanChanged
                    | Disposition::Committed { .. }
                    | Disposition::Fault => RefusalReason::Fault,
                })
            }
        };
        (EventOverlay::new(outcome), vec![], effects)
    }

    /// An editor names a field of its mounted view. Its offsets refer to a
    /// version of that field, and only the author learns which event made
    /// the next version. Keep the version in the log for a resumed stream.
    fn prepare_edit(
        &self,
        peer: &Peer,
        message: &EventMessage,
        installed: &InstancePlan,
        instance: SpaceId,
        verified: &commonfabric_core_exec::VerifiedPlan<'_>,
    ) -> Result<Prepared, Unprepared> {
        use crate::exec_core::{
            bound_columns, collaborative, composition::mapped_edit, default_singleton,
        };
        use commonfabric_core_store::schema::Value as Stored;
        let actor = peer.session.principal;
        let submission = Submission::decode(&message.arguments).ok_or(ReasonClass::Invalid)?;
        let live = self.live.ok_or(ReasonClass::Unavailable)?;
        let part = if let Some(applied) = &self.applied {
            let part = applied
                .take()
                .or_else(|| live.applied_action(peer, message, None))
                .ok_or(ReasonClass::NotFound)?;
            Some(part)
        } else {
            None
        };
        let nested = submission
            .editor
            .at
            .as_ref()
            .is_some_and(|at| !at.path.is_empty());
        if nested != part.is_some() {
            return Err(ReasonClass::NotFound.into());
        }
        let input = live
            .engine
            .as_ref()
            .and_then(|engine| {
                engine.editor_input(peer, &submission.editor, installed.hash, instance)
            })
            .ok_or(ReasonClass::NotFound)?;
        let plan = &installed.plan;
        let mut state = None;
        let Projection {
            mut world,
            session,
            policy,
            mut labels,
            classes,
            external_fields,
            borrowed,
            positions,
            ..
        } = if let Some(part) = part {
            state = Some(part.state);
            part.projection
        } else {
            self.project_with(
                actor,
                Some(peer),
                instance,
                installed,
                false,
                &mut Default::default(),
                None,
                peer.limit(live).as_ref(),
            )
            .ok_or(ReasonClass::NotFound)?
        };
        let address = world.inputs.get(&input).ok_or(ReasonClass::NotFound)?;
        let field = collaborative::field(plan, address);
        let relation = address.0.relation;
        if external_fields.contains(&FieldUse {
            relation,
            field: address.1,
        }) || borrowed.contains_key(&relation)
        {
            return Err(ReasonClass::Unsupported(Unsupported::Linked).into());
        }
        let part = if let Some(rows) = &state {
            let at = rows.get(&address.0).ok_or(ReasonClass::NotFound)?;
            let history = self
                .reader
                .borrow_mut()
                .read(|snapshot| {
                    commonfabric_core_exec::runtime::collaborative::durable::load(
                        snapshot, field, true,
                    )
                })
                .map_err(Unprepared::fault)?;
            world.text.insert(address.clone(), history);
            Some(at)
        } else {
            None
        };
        let (mut caller, viewer) = policy.session(&session, 0, &labels)?;
        caller.bind_session_key(peer.verified.signer().as_str().into());
        if let Some(creator) = live.core.instance_creator(Id::from_bytes(instance)) {
            caller.bind_owner(did(&creator.0).as_str().into());
        }
        world.check_presence(&mut labels, &viewer, input)?;
        // Keep the mapper's decision for a retry even if the text moves on.
        let (mut run, version) = mapped_edit(
            &Evaluator::new(
                verified,
                &world,
                &caller,
                &self.application.identity,
                &Default::default(),
                &Default::default(),
            ),
            &mut labels,
            input,
            (submission.base, submission.changes),
        )
        .map_err(Unprepared::Answer)?;
        let entry = run.changes.pop().ok_or(ReasonClass::Invalid)?;
        let scope = write_scope(plan, &entry.change).ok_or(ReasonClass::Invalid)?;
        let required =
            needed_role(scope, None).ok_or(ReasonClass::Unsupported(Unsupported::TabValue))?;
        if peer.access(live).is_none_or(|role| role < required) {
            return Err(peer.missing_role(live, required).into());
        }
        live.core.check_sender_commit(actor, Some(required))?;
        let Change::Set(key, column, value) = &entry.change else {
            return Err(ReasonClass::Invalid.into());
        };
        if (key, column) != (&address.0, &address.1) {
            return Err(ReasonClass::Invalid.into());
        }
        let shape = labels.resolve(&value.label).map_err(Unprepared::fault)?;
        let class = classes
            .find_class(shape)
            .ok_or_else(|| Unprepared::fault("text field label class"))?;
        let mut effects = Effects::default();
        if super::cursor::check_loads() {
            let operation = labels.resolve(&entry.label).map_err(Unprepared::fault)?;
            effects.edit_labels.push(operation.clone());
            effects.edit_labels.push(shape.clone());
        }
        let personal = scope == Scope::PerUser;
        let disposition = Disposition::Committed {
            positions: call::Positions {
                space: positions.space + u64::from(!personal),
                user: personal.then(|| positions.user.unwrap_or_default() + 1),
            },
            result: call::Shown::Value(Stored::Int(
                version.try_into().map_err(|_| ReasonClass::Invalid)?,
            )),
            minted: vec![],
        };
        let mut overlay =
            EventOverlay::new(invocation(self.generation, message, disposition, true));
        if let Some(at) = part {
            use commonfabric_core_exec::runtime::collaborative::durable;
            use commonfabric_core_store::{
                instances::Labeled,
                sequencer::{OwnedWrite, PartEdit},
            };
            // The mapper needs the original row. Only the sparse value and
            // history belong to the part, as for an assignment by a handler.
            let previous = &world.rows[key].fields[column];
            let ty = plan.relations[&relation].fields[column].ty.ty;
            let initial = Labeled {
                value: client::encode_field(plan, ty, previous)?,
                label: classes
                    .find_class(labels.resolve(&previous.label).map_err(Unprepared::fault)?)
                    .ok_or_else(|| Unprepared::fault("text field label class"))?,
            };
            let partition = if personal { policy.partition } else { 0 };
            effects.part_text.push(super::compose::PartText {
                field,
                plan: plan.clone(),
                row: at.text_seed(field, partition, &initial),
            });
            durable::prepare(
                &entry,
                |_| Ok(field),
                |_| Ok(class),
                |write| {
                    effects.edits.push(write);
                    Ok(())
                },
            )
            .map_err(Unprepared::fault)?;
            overlay.parts.insert((at.instance, partition));
            overlay.part_text.push(PartEdit {
                field,
                instance: at.instance,
                principal: personal.then_some(actor.0),
                write: OwnedWrite {
                    site: at.column(&FieldUse {
                        relation,
                        field: *column,
                    }),
                    lineage: at.lineage,
                    owner: at.owner,
                    value: Labeled {
                        value: client::encode_field(plan, ty, value)?,
                        label: class,
                    },
                },
            });
            return Ok((overlay, vec![], effects));
        }
        effects.editor = Some((entry, field, class));
        // A person's defaulted singleton may exist only in the projection.
        // Stage its original text before applying the mapped operation.
        let missing = self
            .reader
            .borrow_mut()
            .read(|s| {
                if s.get(field.relation, &field.row)?.is_some() {
                    return Ok(None);
                }
                let id = Id::from_bytes(instance);
                let bindings = match s.instance(id)? {
                    Some(child) => s.authenticated_bindings(child)?,
                    None => s.bindings(id)?,
                };
                Ok(Some(bound_columns(&policy.inputs, &bindings)))
            })
            .map_err(Unprepared::fault)?;
        if let Some(bound) = missing {
            let mut row = default_singleton(
                plan,
                &policy,
                relation,
                field.row,
                personal.then_some(actor),
                &classes,
                &bound,
            )
            .map_err(Unprepared::fault)?;
            let staged = std::cell::RefCell::new(vec![]);
            let stage = |shape: &commonfabric_core_kernel::FactoredLabel| {
                if let Some(id) = classes.find_class(shape) {
                    return Ok(id);
                }
                let mut staged = staged.borrow_mut();
                let index = staged.iter().position(|label| label == shape);
                let index = index.unwrap_or_else(|| {
                    staged.push(shape.clone());
                    staged.len() - 1
                });
                classes.next_class(index).map_err(Unprepared::fault)
            };
            let class = |label| stage(labels.resolve(label).map_err(Unprepared::fault)?);
            // The row keeps the labels that the page shows its values with.
            let shown = world.rows.get(&address.0).ok_or(ReasonClass::NotFound)?;
            let def = &plan.relations[&relation];
            row.labels.existence = class(&shown.existence)?;
            for (&id, value) in &shown.fields {
                let column = FieldUse {
                    relation,
                    field: id,
                };
                if external_fields.contains(&column) {
                    row.fields.remove(&id.0);
                }
                let scope = plan.interface.field_scopes.get(&column);
                let label = match scope.is_some_and(|scope| *scope != def.scope) {
                    true => row.labels.existence,
                    false => class(&value.label)?,
                };
                row.field_labels.insert(id.0, label);
            }
            super::label_absent(def, &mut row, |id| shown.fields.contains_key(&id));
            let layout = layout::Layout::load(
                &mut self.reader.borrow_mut(),
                Some(&self.application.plans),
                field.relation,
                (plan, installed.hash),
            )?;
            let lock = |version| {
                let lock = self.reader.borrow_mut().read(|s| s.source_lock(version));
                lock.ok().flatten()
            };
            let table = layout.fit(def, &mut row, lock, &self.application.unmatched)?;
            let first = classes.next_class(0).map_err(Unprepared::fault)?;
            for &index in &layout.indexes {
                let label = {
                    let staged = staged.borrow();
                    let shape = |id: u32| {
                        let new = || staged.get(id.checked_sub(first)? as usize);
                        classes.class_shape(id).or_else(new)
                    };
                    row.index_label(table, index, shape)
                };
                let label = label.ok_or_else(|| Unprepared::fault("text index label class"))?;
                row.visibility.insert(index, stage(&label)?);
            }
            effects.staged_labels = staged.into_inner();
            overlay.upserts.push((field.relation, row));
        }
        Ok((overlay, vec![], effects))
    }

    /// Runs an event and prepares what it stores. `decided` is what an earlier run of
    /// the event found that its handlers read.
    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &self,
        input: Input<'_>,
        installed: &InstancePlan,
        instance: [u8; 32],
        handler: HandlerId,
        event: &QueuedEvent,
        registry: &Registry,
        full: bool,
        request_time: i64,
        prefix: Option<&Prefix>,
        decided: Option<&commonfabric_core_kernel::FactoredLabel>,
    ) -> Result<Prepared, call::Reason> {
        let seen = Default::default();
        let result = self.prepare_event(
            input,
            installed,
            instance,
            handler,
            event,
            registry,
            full,
            request_time,
            prefix,
            decided,
            &seen,
        );
        let failure = match result {
            Ok(prepared) => return Ok(prepared),
            Err(Unprepared::Refused(reason)) if reason.class() == ReasonClass::Unavailable => {
                return Err(reason);
            }
            Err(failure) => failure,
        };
        // A failure after a handler ran can reveal what the handler read.
        let observation = seen
            .into_inner()
            .filter(|_| matches!(input, Input::Verb(..) | Input::Call(_)));
        let disposition = match failure {
            Unprepared::Refused(reason) => {
                if observation.as_ref().is_none_or(|seen| {
                    seen.as_ref()
                        .is_some_and(|o| o.label.confidentiality.is_empty())
                }) {
                    return Err(reason);
                }
                Disposition::Refused { reason }
            }
            Unprepared::Answer(disposition) => disposition,
        };
        let mut prepared = self.declined(
            input,
            if matches!(observation, Some(None)) {
                Disposition::Undisclosed
            } else {
                disposition
            },
        );
        if let Some(observation) = observation {
            prepared.0.commit_decision.record_invocation(observation);
        }
        Ok(prepared)
    }

    /// `seen` gets the label of what the outcome tells, once a handler has run.
    #[allow(clippy::too_many_arguments)]
    fn prepare_event(
        &self,
        input: Input<'_>,
        installed: &InstancePlan,
        instance: [u8; 32],
        handler: HandlerId,
        event: &QueuedEvent,
        registry: &Registry,
        full: bool,
        request_time: i64,
        prefix: Option<&Prefix>,
        decided: Option<&commonfabric_core_kernel::FactoredLabel>,
        seen: &std::cell::RefCell<Option<Option<ObservationLabel>>>,
    ) -> Result<Prepared, Unprepared> {
        let plan = &installed.plan;
        let assets;
        let checked;
        let applied = self.applied.as_ref();
        let verified = if applied.is_some() {
            installed.plan.verified()
        } else if !plan.sub_plans.is_empty() {
            assets = self
                .application
                .assets(self.store, installed.hash)
                .map_err(|_| ReasonClass::Invalid)?;
            assets
                .root(installed.hash)
                .ok_or(ReasonClass::Invalid)?
                .installed
                .verified()
        } else {
            checked = installed.checked().ok_or(ReasonClass::Invalid)?;
            checked.verified()
        };
        let actor = PrincipalId(event.principal);
        let declined = |d| Ok::<_, Unprepared>(self.declined(input, d));
        let (peer, definition, required) = match input {
            Input::Edit(peer, message) => {
                return self.prepare_edit(peer, message, installed, instance, &verified);
            }
            Input::Verb(peer, m, required, _) => {
                let definition = verified
                    .session_handler(handler)
                    .ok_or(ReasonClass::NotFound)?;
                if m.plan.is_some_and(|hash| hash != installed.hash.0) {
                    return declined(Disposition::PlanChanged);
                }
                (Some(peer), definition, required)
            }
            Input::Issue(peer, ..) => (
                peer,
                plan.handlers.get(&handler).ok_or(ReasonClass::NotFound)?,
                verb_role(plan, handler).unwrap_or(Role::Reader),
            ),
            Input::Response(_) | Input::Member(..) | Input::Demand(..) => (
                None,
                plan.handlers.get(&handler).ok_or(ReasonClass::NotFound)?,
                verb_role(plan, handler).unwrap_or(Role::Reader),
            ),
            Input::Call(call) => (
                Some(call.session),
                plan.handlers.get(&handler).ok_or(ReasonClass::NotFound)?,
                verb_role(plan, handler).unwrap_or(Role::Reader),
            ),
        };
        // An exact view and its writer see the same rows in this turn. Run
        // the display admission checks even when the writer can share them.
        let reviewed =
            matches!(input, Input::Verb(..)) && plan.interface.reviewed_writers.contains(&handler);
        // A template writer needs an admitted mount. An exported verb with
        // the same number cannot supply the control's evidence.
        if reviewed && installed.ui.is_none() && plan.template_actions(handler).next().is_some() {
            return Err(ReasonClass::Evidence.into());
        }
        let mounted_review = reviewed && installed.ui.is_some();
        let share = mounted_review
            && installed.branch.is_none()
            && plan.interface.listing_reads.is_empty()
            && !plan.relations.values().any(|r| r.allow_skip);
        // A direct read uses the peer's identity and tab. Both can differ
        // from those of the person whose event the merge replays.
        let direct = super::cursor::direct(self.live, peer, installed.branch.is_some())
            .filter(|_| !self.replaying);
        // Reviewing the action evaluates the mounted template, which
        // reads relations the handler's effects do not name.
        // Admission checks the existence of every reference, even
        // when the handler never reads any of the row's fields.
        let named = {
            let supplied;
            let argument = match input {
                _ if full => None,
                Input::Verb(_, message, ..) if direct.is_some() => {
                    supplied = commonfabric_core_abi::Core::pending_arguments(
                        &message.arguments,
                        &commonfabric_core_kernel::LabelDictionary::new().public(),
                    )
                    .ok_or(ReasonClass::Invalid)?;
                    Some(&supplied)
                }
                Input::Issue(peer, _, _, argument, ..) if direct.is_some() || peer.is_none() => {
                    Some(argument)
                }
                Input::Call(call) => Some(call.argument),
                _ => None,
            };
            argument.and_then(|argument| {
                let ty = definition.argument_row_type;
                let mut rows = std::collections::BTreeSet::new();
                client::visit_event_rows(plan, ty, argument, |row| {
                    rows.insert(*row.id.as_bytes());
                })?;
                // A control can belong to a row that its argument omits.
                // Its ID alone gives no relation to load for may_name_owner.
                if let Input::Verb(_, message, ..) = input
                    && let Some(owner) = message.owning_row.as_deref()
                    && !rows.contains(owner)
                {
                    return None;
                }
                // A press or call resolves its instance handles below. Other
                // events need the stored rows that refer to those instances.
                let unresolved = !matches!(input, Input::Verb(..) | Input::Call(_))
                    && commonfabric_core_exec::instances::contains_instance_handle(plan, ty);
                super::cursor::handler(plan, handler, rows, unresolved)
            })
        };
        // An open page has the rows that it shows.
        let complete = named.is_none() && applied.is_none();
        // A review shares the handler's projection. A stored window can miss
        // an edited row or use an old filter from a different relation.
        let mut review_inputs = Vec::new();
        let named = named.filter(|named| {
            if share && let Some(edits) = prefix {
                if named
                    .window_relations()
                    .any(|relation| edits.keys().any(|(key, _)| key.relation == relation))
                {
                    return false;
                }
                review_inputs.extend(named.window_inputs());
            }
            true
        });
        let mut applied_action = None;
        let mut parent = None;
        let mut state = crate::exec_core::part_state::Rows::new();
        let mut projection = if let Some(applied) = applied {
            let Input::Verb(peer, message, ..) = input else {
                return Err(ReasonClass::Evidence.into());
            };
            let part = applied
                .take()
                .or_else(|| self.live?.applied_action(peer, message, None))
                .ok_or(ReasonClass::Evidence)?;
            parent = Some(part.parent);
            state = part.state;
            applied_action = part.action;
            part.projection
        } else {
            match direct {
                Some((live, peer)) => {
                    let windows = named
                        .iter()
                        .flat_map(super::cursor::Named::window_relations)
                        .collect();
                    live.projection_of(
                        peer,
                        instance,
                        installed,
                        share,
                        named,
                        &windows,
                        None,
                        None,
                        false,
                        self.began,
                        self.event_labels,
                    )
                }
                None => {
                    let labels = &mut commonfabric_core_kernel::LabelDictionary::new();
                    let reader = match input {
                        Input::Demand(reader, _) => reader.peer,
                        _ => peer,
                    };
                    self.project_with(
                        actor, reader, instance, installed, false, labels, named, None,
                    )
                }
            }
            .ok_or(ReasonClass::NotFound)?
        };
        let narrowed = projection.narrowed;
        if let Some(rows) = prefix {
            // Only the projection knows which stored fields supply the inputs.
            let edited = rows.keys().map(|(key, _)| key.relation);
            let filters = review_inputs.iter().filter_map(|input| {
                projection
                    .policy
                    .inputs
                    .get(input)
                    .map(|field| field.relation)
            });
            if !full && edited_index(edited, &projection.seeks, filters) {
                return self.prepare_event(
                    input,
                    installed,
                    instance,
                    handler,
                    event,
                    registry,
                    true,
                    request_time,
                    prefix,
                    decided,
                    seen,
                );
            }
            if !projection.borrowed.is_empty() || !projection.external_fields.is_empty() {
                return Err(ReasonClass::Invalid.into());
            }
            let mut written: Vec<_> = rows
                .iter()
                .map(|((key, _), row)| client::ConfirmedRow {
                    relation: key.relation,
                    row: row.clone().into(),
                })
                .collect();
            self.reader
                .borrow_mut()
                .read(|s| layout::fit_earlier_plan(plan, s, &mut written))
                .map_err(Unprepared::fault)?;
            // The setter is public. Carry forward any certificates on the
            // unchanged fields before recomputing the displayed disclosures.
            let mut mapped = BTreeMap::new();
            for &id in written.iter().flat_map(|r| r.row.field_labels.values()) {
                if id != self.application.public
                    && let std::collections::btree_map::Entry::Vacant(slot) = mapped.entry(id)
                {
                    let label = super::cursor::resolved_class(&projection.classes, id)
                        .and_then(super::bindings::portable)
                        .ok_or_else(|| Unprepared::fault("projection label"))?;
                    slot.insert(projection.labels.intern(label).map_err(Unprepared::fault)?);
                }
            }
            client::update_rows(
                &mut projection.world,
                &projection.policy,
                plan,
                written,
                &mapped,
                &projection.labels.public(),
                &Default::default(),
            )?;
        }
        let mut template = None;
        if mounted_review && let Input::Verb(peer, message, ..) = input {
            let (action, view) = crate::directory::gesture::challenge(peer, message)
                .ok_or_else(|| review_failure(peer, message))?;
            let live = self.live.ok_or(ReasonClass::Evidence)?;
            let source = if share {
                super::windows::Review::Shared(installed.hash, &mut projection)
            } else {
                super::windows::Review::Fresh(&mut projection.labels)
            };
            template = Some((
                action,
                (if applied.is_some() {
                    applied_action
                } else {
                    live.review_action(peer, instance, handler, &action, view, source)
                })
                .ok_or_else(|| self.notes.unshown(ReasonClass::Evidence))?,
            ));
        }
        let Projection {
            seeks,
            configured,
            origins,
            policy,
            session,
            complete: complete_relations,
            mut world,
            home_inputs,
            external_fields,
            borrowed,
            mut labels,
            positions,
            classes,
            contextual,
            ..
        } = projection;
        // No read finds the rows that earlier events of this batch wrote.
        let written = prefix
            .is_some_and(|rows| !rows.is_empty())
            .then_some(instance);
        if let (Some(live), Some(peer)) = (self.live, peer) {
            live.attach_root(peer, installed, handler, written, &mut world, &mut labels)?;
        }
        Self::offer(registry, plan, &mut world);
        let (mut caller, actor_display) = policy.session(&session, 0, &labels)?;
        let limit = peer.and_then(|peer| match self.live {
            Some(live) => peer.limit(live),
            None => peer.verified.limit(
                self.application.space_id,
                &commonfabric_core_exec::roles::SpaceRoles::new(self.store.members()),
            ),
        });
        let told = crate::exec_core::told(&policy, limit.clone(), &session, &labels)?;
        let display = told.as_ref().unwrap_or(&actor_display);
        if let Some(creator) = self.core.and_then(|core| {
            core.instance_creator(commonfabric_core_ir::identity::Id::from_bytes(instance))
        }) {
            caller.bind_owner(did(&creator.0).as_str().into());
        }
        if let Input::Issue(Some(peer), ..) = input {
            if peer.detached {
                caller.clear_session_key();
            } else {
                caller.bind_session_key(did(&peer.session.session_signing_key).as_str().into());
            }
        }
        if let Input::Call(call) = input {
            if let Some(key) = call.session_key {
                caller.bind_session_key(key.into());
            } else {
                caller.clear_session_key();
            }
        }
        let mut shown = Vec::new();
        let mut claim = None;
        if let Input::Verb(peer, message, _, origin) = input {
            use commonfabric_core_exec::cfc::ReviewTarget;
            let (key, settings) = match origin {
                Origin::Live(settings) => (Some(peer.session.session_signing_key), Some(settings)),
                Origin::Replay { signer, .. } => (signer, None),
            };
            if let Some(key) = key {
                caller.bind_session_key(did(&key).as_str().into());
            } else {
                caller.clear_session_key();
            }
            let target = if plan.interface.trusted_actions.contains_key(&handler)
                || plan.field_actions(handler).next().is_some()
            {
                ReviewTarget::resolve_row(plan, handler, &world)
                    .map_err(|_| self.notes.unread(&world, ReasonClass::Evidence))?
                    .map(|(row, contract)| ReviewTarget {
                        plan: installed.hash,
                        handler,
                        instance,
                        row,
                        contract,
                        ingress: event.ingress,
                    })
            } else {
                None
            };
            if let Some((_, state)) = &template
                && target.is_none()
                && !plan.reviews_membership(handler)
                && !plan.template_actions(handler).any(|c| c == state.contract)
            {
                return Err(ReasonClass::Evidence.into());
            }
            let surface = settings.and_then(|settings| match template.as_ref() {
                Some((action, state)) => {
                    settings.surface(installed.hash, handler.0, Some((action, state)))
                }
                None => settings.surface(installed.hash, definition.exported_verb?.0, None),
            });
            if surface.is_some() || target.is_some() || message.evidence.is_some() {
                let approval = verify_gesture(
                    &mut self.reader.borrow_mut(),
                    peer,
                    message,
                    surface.as_ref(),
                    &mut caller,
                    target,
                    template.as_ref().map(|(binding, state)| TemplatePress {
                        state,
                        binding,
                        plan: installed.hash,
                        handler,
                        space: self.application.space_id,
                        ingress: event.ingress,
                    }),
                );
                let approval = approval
                    .map_err(|_| review_failure(peer, message))?
                    .ok_or_else(|| review_failure(peer, message))?;
                let id = approval.id;
                // Only the verified interaction review binds the act list in
                // signed_slice. The legacy nonce signature covers no acts.
                if approval.slice.is_some()
                    && let Some((_, action)) = &template
                {
                    shown.clone_from(&action.acts);
                }
                self.render_slice.set(approval.slice);
                let consumed = ConsumedClaim {
                    class: self.application.public,
                    id,
                };
                // A call into another space holds its review until it settles.
                let held = self
                    .reader
                    .borrow_mut()
                    .read(|s| commonfabric_core_store::calls::reviewed(s, &id))
                    .map_err(Unprepared::fault)?;
                if held || classes.is_consumed(&consumed) {
                    return Err(ReasonClass::Evidence.into());
                }
                claim = Some(id);
            }
        }
        // Replay takes the original labels from admission, even when the
        // signing session has since closed or changed its read bound.
        let logged_label = |index: usize| {
            event
                .arguments
                .get(index)
                .and_then(|a| classes.class_shape(a.label))
                .and_then(super::bindings::portable)
                .ok_or_else(|| Unprepared::fault("logged argument label"))
        };
        let mut external = BTreeMap::new();
        let mut values = client::TabValues::default();
        let mut carried = columns::Carried::default();
        // The instances in the tab's values of which the handler can read a field.
        let mut kept = std::collections::BTreeSet::new();
        let mut protected = BTreeMap::new();
        let tab_label = if installed.ui.is_some()
            && let Input::Verb(peer, m, ..) = input
        {
            let supplied = labels.intern(logged_label(1)?).map_err(Unprepared::fault)?;
            values = commonfabric_core_abi::Core::tab_values(
                &m.session_values,
                &supplied,
                &Default::default(),
            )
            .ok_or(ReasonClass::Invalid)?;
            carried = crate::resolve::take_called(plan, definition, &policy, &mut values)
                .filter(|_| {
                    crate::resolve::valid_tab_values(plan, definition, &policy, &world, &values)
                })
                .ok_or(ReasonClass::Invalid)?;
            if let Some(ui) = &installed.ui {
                let named = crate::exec_core::demand::stated_rows(plan, &values);
                ui.named.replace(named);
            }
            for (slot, value) in values.iter_mut() {
                let ty = plan.relations[&slot.relation].fields[&slot.field].ty.ty;
                super::inputs::instance_arguments(plan, ty, value, &mut kept, &mut external, true)
                    .ok_or(ReasonClass::Invalid)?;
            }
            // A handler can copy a reference without reading the instance.
            // Its label therefore applies before the limit on field reads.
            if let Some(live) = self.live {
                let branch = installed.branch.as_ref().map(|(view, _)| view.branch_id);
                let mut named: std::collections::BTreeSet<_> =
                    kept.iter().map(|&(id, _)| id).collect();
                for value in carried_values(&mut carried) {
                    super::inputs::store_handles(value, &mut external)
                        .ok_or(ReasonClass::Invalid)?;
                    named.extend(value.instances());
                }
                for id in named {
                    if !external.contains_key(&id)
                        && let Some((_, existence)) = live.visible_instance(peer, id, branch)
                        && existence != Default::default()
                    {
                        let label = labels.intern(existence).map_err(Unprepared::fault)?;
                        protected.insert(id, label);
                    }
                }
            }
            if !protected.is_empty() {
                for value in carried_values(&mut carried) {
                    super::inputs::observe_instances(value, &protected, &mut labels)
                        .ok_or_else(|| Unprepared::fault("instance observation"))?;
                }
            }
            kept.retain(|&(_, interface)| {
                installed.branch.is_none()
                    && self.live.is_some()
                    && commonfabric_core_exec::issues::reads_instance(
                        plan,
                        definition.function,
                        interface,
                    )
            });
            Some(supplied)
        } else {
            None
        };
        let mut supplied = None;
        if let Input::Verb(peer, m, ..) = input {
            let class = logged_label(0)?;
            let mut argument = commonfabric_core_abi::Core::pending_arguments(
                &m.arguments,
                &labels.intern(class).map_err(Unprepared::fault)?,
            )
            .ok_or(ReasonClass::Invalid)?;
            let mut edges = std::collections::BTreeSet::new();
            let mut wishes = std::collections::BTreeSet::new();
            super::inputs::instance_arguments(
                plan,
                definition.argument_row_type,
                &mut argument,
                &mut edges,
                &mut external,
                false,
            )
            .ok_or(ReasonClass::Invalid)?;
            if installed.branch.is_none()
                && !plan.interface.requires.is_empty()
                && plan.inputs.iter().any(|(id, slot)| {
                    slot.wish.is_some()
                        && !world.inputs.contains_key(id)
                        && commonfabric_core_exec::instances::contains_instance_handle(
                            plan, slot.ty,
                        )
                })
            {
                let wish_bindings = BTreeMap::new();
                let wish_authority = BTreeMap::new();
                let eval = commonfabric_core_exec::eval::Evaluator::new(
                    &verified,
                    &world,
                    &caller,
                    &self.application.identity,
                    &wish_bindings,
                    &wish_authority,
                );
                let mut wished = std::collections::BTreeSet::new();
                for (&input, slot) in &plan.inputs {
                    if slot.wish.is_none()
                        || world.inputs.contains_key(&input)
                        || !commonfabric_core_exec::instances::contains_instance_handle(
                            plan, slot.ty,
                        )
                    {
                        continue;
                    }
                    let Ok(datum) = eval.wish(input, &mut labels) else {
                        continue;
                    };
                    commonfabric_core_exec::instances::visit_handles(
                        plan,
                        slot.ty,
                        &datum,
                        &mut |id, interface| {
                            wished.insert((id, interface));
                        },
                    )
                    .map_err(Unprepared::fault)?;
                }
                for &(id, _) in &wished {
                    if let Some(target) = self.application.homes.external(
                        peer.session.principal,
                        Some(&peer.verified),
                        id,
                    ) {
                        external.entry(id).or_insert(target);
                    }
                }
                wishes = wished;
            }
            kept.retain(|edge| !edges.contains(edge) && !wishes.contains(edge));
            kept = kept.into_iter().take(MAX_KEPT).collect();
            if !edges.is_empty() || !wishes.is_empty() || !kept.is_empty() {
                let live = self
                    .live
                    .filter(|_| installed.branch.is_none())
                    .ok_or(ReasonClass::NotFound)?;
                let mut host = crate::exec_core::composition::Frame::directory(
                    installed.hash,
                    commonfabric_core_ir::identity::Id::from_bytes(instance),
                    session.clone(),
                    caller.clone(),
                    world,
                    positions.space,
                );
                // An event can name the instance that it is sent to.
                let trail = Trail::outside();
                for &(id, interface) in edges.union(&wishes).chain(&kept) {
                    // The handler can still pass on an instance of the tab that it
                    // cannot read, or call it. Only a read of its fields is
                    // refused then, and the receipt names no position of it.
                    let before = kept.contains(&(id, interface)).then(|| {
                        (
                            host.world.clone(),
                            self.notes.observed.borrow().clone(),
                            self.notes.remote.borrow().missing.clone(),
                            self.notes.busy_sources.borrow().clone(),
                            self.notes.blocked.borrow().clone(),
                        )
                    });
                    // A page names an instance of another space by the handle
                    // that this space stored for it.
                    let target = self.foreign_instance(&external, id)?;
                    if let Some(target) = target
                        && let Some(directory) = self.application.directory.upgrade()
                        && directory.elsewhere(target.space)
                    {
                        // A handler cannot read the fields of an instance on
                        // another server.
                        if before.is_some() {
                            host.world.withheld.instance(id, target.space);
                        } else {
                            let edge = (id, interface);
                            live.project_argument(
                                &directory,
                                peer,
                                &mut host,
                                &verified,
                                edge,
                                target,
                                &mut labels,
                            )?;
                        }
                        continue;
                    }
                    let wished = before.is_none() && !edges.contains(&(id, interface));
                    let mut audience = labels.public();
                    let projected = live.project_handle(
                        peer,
                        &mut host,
                        &verified,
                        (id, interface, &mut audience),
                        target,
                        (&mut labels, &mut Default::default()),
                        &trail,
                    );
                    if let Some((world, observed, missing, busy, blocked)) = before {
                        // A space that could not be read keeps only a handler
                        // waiting that reads the instance.
                        let closed = (self.notes.busy_sources.borrow())
                            .difference(&busy)
                            .next()
                            .copied();
                        let source = match target {
                            Some(address) => (live.absence(target) == UnavailableReason::Syncing)
                                .then_some(address.space),
                            None => closed,
                        };
                        if !matches!(projected, Some(Ok(_))) || closed.is_some() {
                            host.world = world;
                            self.notes.observed.replace(observed);
                            self.notes.remote.borrow_mut().missing = missing;
                            self.notes.busy_sources.replace(busy);
                            self.notes.blocked.replace(blocked);
                            if let Some(space) = source {
                                host.world.withheld.instance(id, space);
                            }
                        }
                        continue;
                    }
                    // While the other space is closed, a handler can store a
                    // reference that this space has already, or not use it.
                    let stored = !wished && self.foreign_instance(&BTreeMap::new(), id)?.is_some();
                    if projected.is_none()
                        && stored
                        && live.withhold(
                            &mut host.world,
                            plan,
                            (id, interface, audience.clone()),
                            target,
                        )
                    {
                        continue;
                    }
                    if matches!(projected, Some(Ok(_))) {
                        if target.is_none() && !wished && !labels.is_public(&audience) {
                            protected.insert(id, audience);
                        }
                        continue;
                    }
                    // Only a handler that reads what a lookup found needs it
                    // (LANG-114).
                    if wished {
                        let edge = (id, interface, audience);
                        let reason = live.absence(target);
                        live.without_projection(&mut host.world, plan, edge, target, reason);
                        continue;
                    }
                    self.notes.remote.borrow_mut().missing.clear();
                    // The whole event waits for a closed space from here on.
                    return Err(match projected {
                        Some(_) => ReasonClass::Invalid,
                        None => live.unprojected(target),
                    }
                    .into());
                }
                if self.notes.awaits_image() {
                    return Err(ReasonClass::Unavailable.into());
                }
                world = host.world;
            }
            if !protected.is_empty() {
                let listed = values
                    .lists
                    .values_mut()
                    .flatten()
                    .flat_map(|row| row.fields.values_mut());
                for value in std::iter::once(&mut argument)
                    .chain(values.fields.values_mut())
                    .chain(listed)
                {
                    super::inputs::observe_instances(value, &protected, &mut labels)
                        .ok_or_else(|| Unprepared::fault("instance observation"))?;
                }
            }
            supplied = Some(argument);
        } else if let Input::Call(call) = input {
            let mut argument =
                commonfabric_core_exec::across::transfer(call.argument, call.labels, &mut labels)?;
            external.clone_from(call.external);
            if commonfabric_core_exec::instances::contains_instance_handle(
                plan,
                definition.argument_row_type,
            ) {
                let mut frame = crate::exec_core::composition::Frame::directory(
                    installed.hash,
                    Id::from_bytes(instance),
                    session.clone(),
                    caller.clone(),
                    world,
                    positions.space,
                );
                self.show_argument(
                    (self.live.ok_or(ReasonClass::Unavailable)?, call.session),
                    (installed, handler),
                    &mut frame,
                    (&external, false),
                    &mut argument,
                    &mut labels,
                )?;
                world = frame.world;
            }
            supplied = Some(argument);
        }
        let stated = tab_label.clone().unwrap_or_else(|| labels.public());
        if let Some(label) = tab_label {
            // Copy the rows only after each reference has the label of the
            // instance's existence (LABEL-32).
            client::tab_lists::state_lists(&mut world, &values.lists, &caller, &label);
            // The path also names state rows of ancestor parts. Only rows
            // bound in this world to a tab relation supply session inputs.
            for key in state.keys() {
                if plan
                    .relations
                    .get(&key.relation)
                    .is_some_and(|relation| relation.scope == Scope::PerSession)
                    && let Some(row) = world.rows.get(key)
                {
                    for (&field, value) in &row.fields {
                        values.fields.insert((key.clone(), field), value.clone());
                    }
                }
            }
        }
        self.admit_calls(plan, handler, &mut world, &mut labels, event)?;
        // Only these events write to a list of another instance so far.
        let lends = installed.branch.is_none()
            && matches!(input, Input::Verb(..) | Input::Call(_) | Input::Response(_));
        let mut lenders = lent::Lenders::new();
        if lends {
            lenders = self.lend(
                actor,
                (plan, handler),
                &borrowed,
                &policy,
                &mut world,
                &mut labels,
            );
        }
        // The browser holds no session field of an instance that the
        // server draws inside a page.
        let mut drawn_by_server = false;
        if installed.ui.is_some()
            && matches!(input, Input::Verb(..))
            && let (Some(live), Some(peer)) = (self.live, peer)
            && installed.branch.is_none()
            && !self.replaying
            && !live.has_page(peer, instance, installed.hash)
        {
            drawn_by_server = true;
            let fields = self.session_fields(peer, instance, installed.hash);
            for (slot, field) in fields.unwrap_or_default() {
                let key = client::session_key(instance, slot.relation, policy.partition);
                let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
                let held = field.restore(plan, ty, &mut labels)?;
                values.fields.entry((key, slot.field)).or_insert(held);
            }
        }
        let gone = client::settle_tab_values(
            &world,
            plan,
            &mut values,
            caller.clearance(),
            &|relation| complete_relations.contains(&relation),
            &mut labels,
        )?;
        if !gone.is_empty() {
            client::tab_lists::restate_lists(&mut world, &values.lists);
        }
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let fetched = std::cell::RefCell::new(commonfabric_core_exec::World::default());
        // A handler often seeks the row it then edits. Keep one complete
        // storage row from this snapshot, before fitting the handler's plan.
        let sought = std::cell::Cell::new(None);
        let recompute = full && super::cursor::check_loads();
        let seek = |range: &commonfabric_core_exec::runtime::KeyRange,
                    limit: usize,
                    dictionary: &mut commonfabric_core_kernel::LabelDictionary| {
            use commonfabric_core_exec::{Refusal, runtime::SeekResult};
            use commonfabric_core_store::schema::Index;
            if recompute
                && matches!(
                    plan.relations[&range.relation].scope,
                    Scope::PerSpace | Scope::PerUser
                )
            {
                return Ok(Some(range.recompute(&world, limit)));
            }
            let Some(ids) = seeks.get(&(range.relation, range.index)) else {
                return Ok(None);
            };
            let relation = range.relation;
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            let index = Index::Declared(range.index.0);
            let prefix = range
                .fields
                .iter()
                .zip(&range.values)
                .map(|(field, value)| {
                    client::encode_field(plan, plan.relations[&relation].fields[field].ty.ty, value)
                        .map(Some)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let scope = super::row_scope(instance, actor, plan.relations[&relation].scope);
            let mut result = SeekResult::default();
            let mut mapped = BTreeMap::new();
            for &id in ids {
                let label = dictionary
                    .intern(
                        super::bindings::portable(
                            super::cursor::resolved_class(&classes, id)
                                .ok_or(Refusal::fault("label class"))?,
                        )
                        .ok_or(Refusal::fault("label class"))?,
                    )
                    .map_err(|_| Refusal::Unavailable)?;
                result.labels.push(label.clone());
                mapped.insert(id, label);
            }
            if result.labels.iter().any(|l| {
                !dictionary
                    .can_access_id(caller.clearance(), l)
                    .unwrap_or(false)
            }) {
                return Ok(Some(result));
            }
            let mut selected = vec![];
            for &class in ids {
                let rows = self
                    .reader
                    .borrow_mut()
                    .read(|s| {
                        s.scoped_window(
                            key,
                            binding::Window {
                                index,
                                class,
                                prefix: &prefix,
                                reverse: false,
                                limit: limit as u32,
                            },
                            Some((scope, policy.time as i64)),
                        )
                    })
                    .map_err(|_| Refusal::InvalidInput)?;
                if let [row] = rows.as_slice() {
                    sought.set(Some(Box::new((key, row.clone()))));
                }
                for row in rows {
                    if row.owner != scope.owner
                        || row.partition != scope.partition
                        || row.visibility.get(&index) != Some(&class)
                    {
                        return Err(Refusal::Unavailable);
                    }
                    selected.push(client::ConfirmedRow {
                        relation,
                        row: row.into(),
                    });
                }
            }
            self.reader
                .borrow_mut()
                .read(|s| layout::fit_earlier_plan(plan, s, &mut selected))
                .map_err(|_| Refusal::InvalidInput)?;
            for client::ConfirmedRow { row, .. } in &selected {
                for &id in row
                    .field_labels
                    .values()
                    .chain([&row.labels.existence, &row.labels.derived])
                {
                    if let std::collections::btree_map::Entry::Vacant(slot) = mapped.entry(id) {
                        let label = super::bindings::portable(
                            super::cursor::resolved_class(&classes, id)
                                .ok_or(Refusal::fault("label class"))?,
                        )
                        .ok_or(Refusal::fault("label class"))?;
                        slot.insert(dictionary.intern(label).map_err(Refusal::from)?);
                    }
                }
            }
            let mut page = commonfabric_core_exec::World::default();
            client::update_rows(
                &mut page,
                &policy,
                plan,
                selected,
                &mapped,
                &dictionary.public(),
                &Default::default(),
            )?;
            let mut loaded = fetched.borrow_mut();
            for (k, v) in &page.rows {
                let order = page.row_order.get(k);
                if let Some(p) = order {
                    loaded.row_order.insert(k.clone(), p.clone());
                }
                if let Some(partition) = page.partitions.get(k) {
                    loaded.partitions.insert(k.clone(), partition.clone());
                    result.partitions.insert(k.clone(), partition.clone());
                }
                loaded.rows.insert(k.clone(), v.clone());
                result.rows.push((k.clone(), v.clone(), order.map(|p| p.0)));
            }
            Ok(Some(result))
        };
        let text_edits = self.edits_since(plan);
        let trigger;
        let together_label = decided
            .map(|label| labels.intern(label.clone()))
            .transpose()
            .map_err(Unprepared::fault)?;
        let mut evaluator = Evaluator::new(
            &verified,
            &world,
            &caller,
            &self.application.identity,
            &query_bindings,
            &authority,
        );
        let delegate = if let Input::Verb(peer, _, _, origin) = input {
            let delegate = match origin {
                Origin::Live(_) => peer.provenance().map(|p| p.delegate),
                Origin::Replay { delegate, .. } => delegate,
            };
            evaluator.origin = if delegate.is_some() {
                EventOrigin::Delegate
            } else {
                EventOrigin::Session
            };
            // Replay restores the page from the branch's session captures.
            // The same handler can also be called through its exported verb.
            // An event of a session without a page carries no mark of one.
            evaluator.from_view = installed.ui.as_ref().is_some_and(|ui| !ui.unseen);
            delegate
        } else {
            None
        };
        // A branch stores no field that declares authorship (LABEL-112).
        let delegate = delegate
            .filter(|_| installed.branch.is_none())
            .map(|id| did(&id.0));
        evaluator.delegate = delegate.as_deref();
        if recompute || !seeks.is_empty() {
            evaluator.seek = Some(&seek);
        }
        evaluator.text_edits = Some(&text_edits);
        evaluator.together = together_label.as_ref();
        let allocations = Default::default();
        if installed.ui.is_some()
            && let Input::Verb(_, m, ..) = input
        {
            evaluator.gone = Some(&gone);
            if template.is_none()
                && m.owning_row.as_deref().is_some_and(|id| {
                    client::tab_lists::has_row(&values.lists, id)
                        || !evaluator.may_name_owner(id, &mut labels)
                })
                || !client::tab_lists::may_name(&evaluator, &values.lists, &mut labels)
            {
                return Err(ReasonClass::NotFound.into());
            }
            evaluator.session_inputs = Some(&values.fields);
        }
        // All runs of the event take their row numbers from one count.
        if matches!(input, Input::Verb(..) | Input::Call(_) | Input::Issue(..)) {
            evaluator.allocations = Some(&allocations);
        }
        let mut fuel = commonfabric_core_exec::runtime::HANDLER_BASE_FUEL;
        // A demand firing can send the requests of many rows in one commit.
        let mut batch = vec![];
        let argument = match input {
            Input::Issue(peer, id, _, arg, source, ..) => {
                let rule = &plan.rules[&id];
                fuel = rule.budget.fuel;
                let live = self.live.ok_or_else(|| Unprepared::fault("live space"))?;
                if !live.core.admits_verb(actor, Some(required)) {
                    return Err(ReasonClass::Role(required).into());
                }
                if plan.interface.trusted_actions.contains_key(&handler)
                    || plan.interface.reviewed_writers.contains(&handler)
                {
                    return Err(ReasonClass::Evidence.into());
                }
                if let Some(peer) = peer {
                    if !peer.active() || peer.verified.live(now()).is_err() {
                        return Err(ReasonClass::ENDED.into());
                    }
                    if peer.access(live).is_none_or(|role| role < required) {
                        return Err(peer.missing_role(live, required).into());
                    }
                }
                self.used.begin();
                let arg = commonfabric_core_exec::across::transfer(arg, source, &mut labels)?;
                trigger = commonfabric_core_exec::outbox::native::disclosure(&arg, &mut labels)
                    .ok_or_else(|| Unprepared::fault("argument disclosure"))?;
                evaluator.trigger = Some(&trigger);
                evaluator.used = Some(&self.used);
                arg
            }
            Input::Member(id, key) => {
                let rule = &plan.rules[&id];
                fuel = rule.budget.fuel;
                let mut counters = Default::default();
                let output = evaluator
                    .query(rule.query, &[], &mut labels, fuel, &mut counters)
                    .map_err(|error| {
                        if world.withheld.read().is_some() {
                            Unprepared::from(self.notes.unread(&world, ReasonClass::Unavailable))
                        } else {
                            Unprepared::from(error)
                        }
                    })?;
                fuel = fuel.saturating_sub(counters.fuel_used);
                output
                    .rows
                    .into_iter()
                    .find(|row| row.id == key)
                    .ok_or(ReasonClass::NotFound)?
                    .record
            }
            Input::Demand(reader, activation) => {
                let mut remaining = plan.rules[&activation.id].budget.fuel;
                batch = activation.arguments(self, reader, &mut labels, &mut remaining)?;
                fuel = plan.rules[&activation.id].budget.fuel;
                batch.pop().ok_or(ReasonClass::Invalid)?
            }
            Input::Edit(..) => unreachable!("An editor supplies no handler argument"),
            Input::Verb(..) => {
                let mut argument = supplied.ok_or(ReasonClass::Invalid)?;
                let author = match (evaluator.origin, &delegate) {
                    (EventOrigin::Session, _) => authored(actor).integrity.pop(),
                    (EventOrigin::Delegate, Some(delegate)) => {
                        Some(commonfabric_core_kernel::IntegrityAtom::AuthoredFor {
                            principal: did(&actor.0),
                            delegate: delegate.clone(),
                        })
                    }
                    _ => None,
                };
                crate::directory::files::admit(
                    &mut argument,
                    (actor, author.as_ref()),
                    self.core.map(|c| c.store()),
                    &mut labels,
                )
                .ok_or(ReasonClass::Invalid)?;
                if let Some((_, template)) = template {
                    let Value::Record(fields) = std::rc::Rc::make_mut(&mut argument.value) else {
                        return Err(ReasonClass::Invalid.into());
                    };
                    fields.extend(template.captures);
                    let ty = definition.argument_row_type;
                    event_fields(plan, ty, &mut argument, &mut labels)?;
                }
                client::event_relations(plan, definition.argument_row_type, &argument)
                    .ok_or(ReasonClass::Invalid)?;
                argument
            }
            Input::Call(_) => {
                let argument = supplied.ok_or(ReasonClass::Invalid)?;
                client::event_relations(plan, definition.argument_row_type, &argument)
                    .ok_or(ReasonClass::Invalid)?;
                trigger = commonfabric_core_exec::runtime::caused_by(&argument.label, &mut labels)
                    .map_err(Unprepared::fault)?;
                evaluator.trigger = Some(&trigger);
                argument
            }
            Input::Response(response) => {
                let shape = classes
                    .class_shape(response.label)
                    .filter(|l| l.exchange_units().is_empty())
                    .ok_or_else(|| Unprepared::fault("response label"))?;
                let label = labels
                    .intern(commonfabric_core_kernel::Label {
                        confidentiality: shape.confidentiality().to_vec(),
                        integrity: shape.integrity().to_vec(),
                    })
                    .map_err(Unprepared::fault)?;
                let (status, bytes) = match &response.response {
                    OutboxResponse::Ok(bytes) => (0, bytes.clone()),
                    OutboxResponse::Error(_) => (1, vec![]),
                    OutboxResponse::Unknown => (2, vec![]),
                };
                Datum::new(
                    Value::Record(
                        [
                            (0, Datum::new(Value::Int(status), label.clone())),
                            (1, Datum::new(Value::Bytes(Bytes(bytes)), label.clone())),
                        ]
                        .into(),
                    ),
                    label,
                )
            }
        };
        let mut given = calls::Given::new(&argument);
        let mut args = vec![argument];
        for &input in definition.state.values() {
            let value = match home_inputs.get(&input) {
                Some(value) => Ok(value.clone()),
                None => evaluator.input(input, &mut labels),
            };
            let missing = match &value {
                Ok(value) => matches!(*value.value, Value::Reason(_)),
                Err(_) => true,
            };
            // A withheld read declines the event below, whatever it held.
            if missing
                && world.withheld.read().is_none()
                && let Some(refusal) = evaluator.wish_refusal(input)
            {
                return declined(refusal);
            }
            let value = value.map_err(|error| {
                if world.withheld.read().is_some() {
                    Unprepared::from(self.notes.unread(&world, ReasonClass::Unavailable))
                } else {
                    Unprepared::from(error)
                }
            })?;
            let place = world.inputs.get(&input);
            // A tab column of a mounted part came from the server's own
            // read. Only the other tab inputs came with the event.
            let supplied = place.is_some_and(|place| {
                !state.contains_key(&place.0) && values.fields.contains_key(place)
            });
            given.add(plan, input, &value, place, supplied);
            args.push(value);
        }
        let failed = |disposition: Disposition, observation| {
            let mut prepared = declined(disposition)?;
            prepared.0.commit_decision.record_invocation(observation);
            Ok(prepared)
        };
        // A later session of the same person can ask for this outcome.
        // Keep the person's labeled receipt and apply the session limit at
        // each delivery (CALL-15, CALL-21).
        let viewer = match input {
            Input::Verb(..) | Input::Call(_) => &actor_display,
            _ => display,
        };
        let invoke = |args, labels: &mut _| {
            let invoked =
                evaluator.invoke_labeled(handler, args, event.ingress, labels, fuel, viewer);
            if world.withheld.read().is_some() {
                return Err(self.notes.unread(&world, ReasonClass::Unavailable));
            }
            Ok(invoked)
        };
        let (mut execution, mut observation) = invoke(args, &mut labels)?;
        // A request that cannot be made does not hold back the others.
        while execution.is_err()
            && let Some(argument) = batch.pop()
        {
            (execution, observation) = invoke(vec![argument], &mut labels)?;
        }
        let (mut run, mut disposition) = match execution {
            Ok(run) => run,
            Err(d) => {
                self.report_unmet(&world, &lenders);
                return failed(d, observation);
            }
        };
        seen.replace(Some(observation.clone()));
        for argument in batch {
            let (execution, _) = invoke(vec![argument], &mut labels)?;
            // The page reads an error for a request that is left out.
            if let Ok((next, _)) = execution {
                run.changes.extend(next.changes);
            }
        }
        let fetched = fetched.into_inner();
        world.partitions.extend(
            fetched
                .partitions
                .iter()
                .map(|(k, p)| (k.clone(), p.clone())),
        );
        let mut sought = sought.into_inner();
        world
            .rows
            .extend(fetched.rows.iter().map(|(k, v)| (k.clone(), v.clone())));
        world.row_order.extend(
            fetched
                .row_order
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        // The labels of a call into another space can depend on every row.
        let calls_another_space = || -> Result<bool, ReasonClass> {
            for entry in &run.changes {
                if let Some(target) = call_target(plan, entry)
                    && let Some(id) = target.instance()
                    && (self.fresh.address(id).is_some()
                        || self.outgoing_target(&external, id)?.is_some())
                {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        // Dense renumbering needs the omitted prefix. Retry before preparing
        // any effects, with fresh allocation counters and the same ingress.
        if !full && (!world.append_fits(&run.changes) || narrowed && calls_another_space()?) {
            return self.prepare_event(
                input,
                installed,
                instance,
                handler,
                event,
                registry,
                true,
                request_time,
                prefix,
                decided,
                seen,
            );
        }
        let refuse_foreign_files = |run: &Run,
                                    plan: &ExecutablePlan,
                                    display: &commonfabric_core_kernel::Clearance,
                                    labels: &mut _| {
            run.refuse_foreign_files(&self.core?.space_id(), plan, display, labels)
        };
        if let Some(disposition) = refuse_foreign_files(&run, plan, display, &mut labels) {
            return declined(disposition);
        }
        if client::tab_lists::leaves_row(plan, &run) {
            return Err(ReasonClass::Invalid.into());
        }
        // Nothing says that an event had an effect if its outcome does not
        // (CALL-16).
        let disclosed = |disposition: &Disposition, observation: &Option<ObservationLabel>| {
            matches!(disposition, Disposition::Committed { .. })
                && told.as_ref().is_none_or(|viewer| {
                    observation.as_ref().is_some_and(|entry| {
                        let label = entry
                            .disposition_label()
                            .unwrap_or_else(|| entry.label.clone());
                        commonfabric_core_kernel::FactoredLabel::try_from(label)
                            .is_ok_and(|shape| viewer.allows(&shape))
                    })
                })
        };
        if installed.ui.is_some()
            && !client::tab_lists::knew_reads(plan, &run, &values, drawn_by_server)
        {
            return Err(ReasonClass::Invalid.into());
        }
        let mut effects = Effects::default();
        let from_tab = installed.ui.is_some() && matches!(input, Input::Verb(..));
        let mut tab = columns::Tab::of_event(&values);
        let sends = run
            .changes
            .iter()
            .any(|entry| call_target(plan, entry).is_some());
        let mut together = commonfabric_core_exec::runtime::Together::default();
        if sends {
            together.ran(&run, &labels).map_err(Unprepared::fault)?;
        }
        if from_tab && sends {
            // A called verb can call back into this instance, in the same tab.
            for ((key, field), value) in &values.fields {
                if let Some(row) = world.rows.get_mut(key) {
                    row.fields.insert(*field, value.clone());
                }
            }
            tab.carry(
                &carried,
                None,
                plan,
                &policy,
                &mut world,
                &caller,
                &stated,
                &mut labels,
            )
            .ok_or(ReasonClass::Invalid)?;
        }
        // No store keeps the values of a tab. A caller without one starts with
        // the values that the instance was created with, or their defaults, and
        // the changes end with the event.
        let left = tab.record(plan, handler, &mut run, |key| state.contains_key(key));
        apply_rows(&mut world, left, &policy.partition.to_le_bytes());
        if let Input::Issue(_, rule, ..) = input
            && let Some((value, label)) =
                commonfabric_core_exec::firing::returned(plan, rule, &run, &mut labels)?
        {
            let label = labels.resolve(&label).map_err(Unprepared::fault)?;
            effects.issue_result = Some((value, label.clone()));
        }

        effects.external = external;
        let access = match self.core {
            Some(core) => core.role(actor),
            None => commonfabric_core_exec::space_instance::role(self.store.members(), actor),
        }
        .map(|role| peer.map_or(role, |p| role.min(p.verified.cap())));
        let staged_labels = std::cell::RefCell::new(Vec::new());
        // Numbers a label, also one that the space has not stored before, for
        // example because the value comes from another space. A client states no
        // label: this one comes from stored labels, the event's evidence and the
        // settings of a service. The executor has checked what a written field
        // requires.
        let stage = |shape: &commonfabric_core_kernel::FactoredLabel| {
            if let Some(id) = classes.find_class(shape) {
                return Ok(id);
            }
            if installed.branch.is_some()
                && let Some(unmarked) = shape.without_direct_event()
            {
                // SPEC-PENDING https://github.com/commonfabric/specs/pull/172
                // A branch can use an existing mark that a person entered the
                // text, but it cannot register a new one.
                return classes
                    .find_class(&unmarked)
                    .ok_or_else(|| ReasonClass::Unsupported(Unsupported::Branch).into());
            }
            let mut staged = staged_labels.borrow_mut();
            let index = staged.iter().position(|v| v == shape).unwrap_or_else(|| {
                staged.push(shape.clone());
                staged.len() - 1
            });
            classes.next_class(index).map_err(Unprepared::fault)
        };
        let class_in = |labels: &LabelDictionary, label: &commonfabric_core_kernel::TimedLabel| {
            stage(labels.resolve(label).map_err(Unprepared::fault)?)
        };
        let mut asked = BTreeMap::<Counted, u32>::new();
        let mut requests = Vec::new();
        let mut membership = None;
        let mut first_rows = false;
        let refuse = |reason: call::Reason,
                      disposition: &Disposition,
                      observation: &Option<ObservationLabel>| {
            if !matches!(input, Input::Verb(..) | Input::Call(_)) {
                return Err(Unprepared::Refused(reason));
            }
            // Where the caller may not learn the outcome, no reason says it.
            let mut prepared = self.declined(
                input,
                match disposition {
                    Disposition::Undisclosed => Disposition::Undisclosed,
                    _ => Disposition::Refused { reason },
                },
            );
            prepared
                .0
                .commit_decision
                .record_invocation(observation.clone());
            Ok(prepared)
        };
        let again = |full, decided: Option<&_>| {
            self.prepare_event(
                input,
                installed,
                instance,
                handler,
                event,
                registry,
                full,
                request_time,
                prefix,
                decided,
                seen,
            )
        };
        // The event's own handler has run. Each call that a run makes runs its
        // verb in turn, and sees what the runs before it changed in its instance.
        let mut participants = vec![Participant {
            instance,
            installed: Runs::Target(installed),
            policy,
            configured,
            caller,
            world,
            home_inputs,
            borrowed,
            external_fields,
            lenders,
            origins,
            seeks,
            state,
            contextual,
            tab,
            changes: vec![],
            changed: Default::default(),
            ordinals: Default::default(),
        }];
        let calls = deliver::Calls {
            input,
            peer,
            event,
            registry,
            session: &session,
            limit,
            viewer,
            known: &effects.external.clone(),
            written,
            allocations: &allocations,
            carried: from_tab.then_some((&carried, &stated)),
            revision: positions.space,
            together: together_label.as_ref(),
            full: full || complete,
        };
        let mut fuel = fuel.saturating_sub(run.fuel_used.max(1));
        let mut required = required;
        let mut pending = std::collections::VecDeque::new();
        // Keep each delivery with its run and label, in order. The genesis
        // must reach a new space before the first verb on its root.
        let mut leaving = Vec::new();
        let mut used_space = false;
        let mut runs = 0;
        // The participant whose handler ran, and whether the event names it.
        let (mut at, mut handler, mut direct) = (0, handler, true);
        let mut made = Vec::new();
        // The texts before the event's first edit of each, and the edits in the order of
        // the runs, with the participant that made each.
        let mut originals = BTreeMap::new();
        let mut edits = Vec::new();
        loop {
            let alone = participants.len() == 1;
            let Participant {
                instance,
                installed,
                policy,
                caller,
                world,
                home_inputs,
                origins,
                state,
                tab,
                changes,
                changed,
                ordinals,
                ..
            } = &mut participants[at];
            let (instance, installed) = (*instance, &**installed);
            // What the event itself names says nothing of a called instance.
            let rule = match input {
                Input::Issue(_, rule, ..) if direct => Some(rule),
                _ => None,
            };
            let plan = &installed.plan;
            // A call writes under the receiving handler's declaration. Include
            // every assignment, even when the stored value would stay the same.
            let declared = verb_role(plan, handler);
            required = run
                .changes
                .iter()
                .filter_map(|entry| write_scope(plan, &entry.change))
                .filter_map(|scope| needed_role(scope, declared))
                .fold(required, Role::max);
            if !matches!(input, Input::Demand(..)) && access.is_none_or(|role| role < required) {
                if matches!(input, Input::Issue(..)) {
                    return Err(ReasonClass::Role(required).into());
                }
                let class = match (self.live, peer) {
                    (Some(live), Some(peer)) => peer.missing_role(live, required),
                    _ => ReasonClass::missing_role(access, required),
                };
                return refuse(
                    call::Reason::from_class(class)
                        .ok_or_else(|| Unprepared::fault("Missing role reason"))?,
                    &disposition,
                    &observation,
                );
            }
            // A merge admits only current writers. Senders can enter through
            // the ordinary space writer alone. A page's request
            // writes nothing here, so whoever may read the page can make it.
            if let Some(core) = self.core
                && !matches!(input, Input::Demand(..))
            {
                core.check_sender_commit(actor, Some(required))?;
            }
            // What each request discloses, with its nested values and what decided that
            // it is made.
            let mut disclosed = BTreeMap::new();
            for (index, entry) in run.changes.iter().enumerate() {
                if let Change::Enqueue(_, payload) = &entry.change {
                    let label =
                        commonfabric_core_exec::outbox::native::disclosure(payload, &mut labels)
                            .and_then(|label| labels.join_ids(&label, &entry.label).ok())
                            .ok_or_else(|| Unprepared::fault("missing request disclosure"))?;
                    disclosed.insert(index, label);
                }
            }
            // Whether the run used data of this space matters for the calls that leave it,
            // also for those of other runs.
            let calls_from_here = run
                .changes
                .iter()
                .filter_map(|entry| call_target(plan, entry))
                .map(Datum::instance)
                .collect::<Vec<_>>();
            if !used_space
                && !(calls_from_here.is_empty() && pending.is_empty() && leaving.is_empty())
            {
                let page = match input {
                    // What the tab can have sent to the handler.
                    Input::Verb(peer, ..) if direct || calls::reads_session(plan, &run, &given) => {
                        let owner = (instance, policy.partition);
                        let mut page = self.call_page(
                            peer,
                            installed,
                            (instance, handler),
                            (world, home_inputs),
                            &carried,
                            tab.given_now(plan, owner),
                        )?;
                        // No page supplied the argument of a called verb. `given`
                        // has what the caller took from the space.
                        page.argument &= direct;
                        Some(page)
                    }
                    _ => None,
                };
                let named = match calls_from_here.is_empty() {
                    true => &[None][..],
                    false => &calls_from_here,
                };
                for &called in named {
                    used_space |= self.used_space(
                        plan,
                        page.as_ref(),
                        &run,
                        &given,
                        called,
                        &effects.external,
                    )?;
                }
            }
            for (index, entry) in run.changes.iter().enumerate() {
                match &entry.change {
                    Change::Create(key, _)
                    | Change::Remove(key)
                    | Change::Set(key, ..)
                    | Change::MoveAfter(key, _) => {
                        changed.entry(key.clone()).or_default().insert(declared);
                    }
                    Change::Space(action, subject) => {
                        let core = self
                            .core
                            .ok_or(ReasonClass::Unsupported(Unsupported::Branch))?;
                        let peer = peer.ok_or(ReasonClass::Unsupported(Unsupported::Call))?;
                        if installed.branch.is_some() {
                            return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
                        }
                        // Every run of the event uses the same displayed acts, each once.
                        let membership = membership
                            .get_or_insert_with(|| core.handler_membership(peer.session, access));
                        match membership.prepare(*action, subject.as_ref(), &mut shown, claim) {
                            Ok(change) => effects.space_changes.push((installed.hash, change)),
                            Err(reason) => return refuse(reason, &disposition, &observation),
                        }
                    }
                    Change::CreateInstance { instance: root, .. }
                        if installed.branch.is_none()
                            && let Destination::Instance(site) = entry.destination
                            && plan.sub_plans[&site].mode == SubPlanMode::NewSpace =>
                    {
                        let handle = root.instance().ok_or(ReasonClass::Invalid)?;
                        let label = labels.resolve(&entry.label).map_err(Unprepared::fault)?;
                        let label = super::bindings::portable(label)
                            .ok_or_else(|| Unprepared::fault("call label"))?;
                        let call = self.create_space(
                            installed,
                            site,
                            handle,
                            label,
                            &mut effects.external,
                        )?;
                        leaving.push((call, runs, entry.label.clone()));
                    }
                    Change::CreateInstance { .. } if installed.branch.is_none() => {
                        let live = self
                            .live
                            .ok_or_else(|| Unprepared::fault("Missing event context"))?;
                        if !matches!(input, Input::Verb(..) | Input::Call(_)) {
                            return Err(ReasonClass::Unsupported(Unsupported::Instance).into());
                        }
                        // The instance can keep a label that the space has not
                        // stored yet, as a row can.
                        let class = |label: &_| class_in(&labels, label).ok();
                        let Destination::Instance(site) = entry.destination else {
                            return Err(ReasonClass::Invalid.into());
                        };
                        let target = plan.sub_plans.get(&site).map(|site| &site.target);
                        let child = if let Some(SubPlanTarget::Plan { .. }) = target {
                            super::compose::child(
                                live, installed, instance, entry, world, &labels, class,
                            )
                            .map_err(Unprepared::fault)?
                        } else {
                            let mut staged = world.clone();
                            apply_rows(&mut staged, &run.changes, &policy.partition.to_le_bytes());
                            let frame = crate::exec_core::composition::Frame::directory(
                                installed.hash,
                                super::Id::from_bytes(instance),
                                session.clone(),
                                caller.clone(),
                                staged,
                                positions.space,
                            );
                            super::compose::capture(
                                live,
                                peer.ok_or_else(|| Unprepared::fault("Missing event context"))?,
                                installed,
                                entry,
                                &frame,
                                origins,
                                &mut labels,
                                |shape| stage(shape).ok(),
                            )?
                        };
                        first_rows |= child.has_rows();
                        effects.children.push(child);
                    }
                    Change::Enqueue(id, payload) => {
                        let effect = &plan.effects[id];
                        let response_role = match input {
                            Input::Demand(..) => None,
                            Input::Issue(.., false) => {
                                note("Request refused (budget): the rule has no allowance".into());
                                continue;
                            }
                            // The marker gets the result directly. No handler runs.
                            _ if rule.is_some_and(|rule| rule.0 == id.0) => None,
                            _ => {
                                let origin = match input {
                                    Input::Verb(..) | Input::Call(..) => required,
                                    _ => required.max(Role::Writer),
                                };
                                let needed = origin.max(response_role(plan, effect.receiver));
                                if access.is_none_or(|role| role < needed) {
                                    note(format!(
                                        "Request refused (role): the request needs {}",
                                        needed.name()
                                    ));
                                    continue;
                                }
                                Some(needed)
                            }
                        };
                        let service = self.service(registry, &effect.sink)?;
                        let sink = service.spec;
                        // `Requests::reserve` counts the requests of a page.
                        if !matches!(input, Input::Demand(..)) {
                            let roles = SpaceRoles::new(self.store.members());
                            let space = self.application.space_id;
                            let payer = Charge {
                                person: roles.payer(space, self.began.unwrap_or(actor)),
                                space,
                                unattended: self.unattended,
                            };
                            let now = event.admitted_at_ms as u64;
                            let second = Counted::Service(sink.sink_id);
                            let second = (second, sink.max_requests, Rates::service_end(now));
                            let unattended = payer.unattended;
                            let day = registry.daily(&sink.sink_id, unattended).map(|requests| {
                                let day = Counted::Day { unattended };
                                (day, requests, Rates::day_end(now))
                            });
                            // A rule waits until both limits admit it. No interval
                            // can fit a single event larger than either limit.
                            let mut exhausted = None;
                            let mut fits = true;
                            for (what, limit, end) in day.into_iter().chain([second]) {
                                let asked = asked.entry(what).or_insert(0);
                                *asked += 1;
                                let sent = registry.rates().sent(what, payer.of(what), now);
                                if sent.saturating_add(*asked) > limit {
                                    if let Counted::Day { .. } = what {
                                        self.over_day.set(Some(limit));
                                    }
                                    exhausted = exhausted.max(Some(end));
                                    fits &= *asked <= limit;
                                }
                                effects.asked.insert((what, payer.of(what)), *asked);
                            }
                            if let Some(at) = exhausted {
                                if fits {
                                    self.over_rate.set(Some(at));
                                }
                                return Err(ReasonClass::Budget.into());
                            }
                        }
                        let ordinal = ordinals.entry(*id).or_default();
                        let mut replay_key = Vec::new();
                        requests.push(OutboxRequest {
                            sink_id: sink.sink_id,
                            person: actor,
                            site: handler_site(instance, *id),
                            ordinal: *ordinal,
                            payload_bytes: if registry.is_harness(&sink.sink_id) {
                                if let Input::Issue(_, _, (_, hops), _, _, presses, _) = input
                                    && let Some(rule) = rule
                                    && rule.0 == id.0
                                    && matches!(
                                        plan.rules[&rule].principal,
                                        RulePrincipal::Writer { agent: true, .. }
                                    )
                                {
                                    crate::connectors::agent_bytes(
                                        payload,
                                        &labels,
                                        self.core.ok_or(ReasonClass::Invalid)?.space_id(),
                                        presses,
                                        hops,
                                        matches!(
                                            plan.rules[&rule].principal,
                                            RulePrincipal::Writer { ceiling: None, .. }
                                        ),
                                    )
                                    .ok_or(ReasonClass::Invalid)?
                                } else {
                                    let Value::Text(text) = &*payload.value else {
                                        return Err(ReasonClass::Invalid.into());
                                    };
                                    // Only a direct projection of authenticated input
                                    // retains its witness. A computed string can have
                                    // identical bytes without having the same author.
                                    let authored = direct
                                    && matches!(input, Input::Verb(..))
                                    && logged_label(0)?.integrity == authored(actor).integrity
                                    && commonfabric_core_exec::outbox::native::direct_event_input(
                                        plan,
                                        handler,
                                        &entry.site,
                                    );
                                    let mut bytes = vec![u8::from(authored)];
                                    bytes.extend_from_slice(text.index_key());
                                    bytes
                                }
                            } else {
                                match &*payload.value {
                                    Value::Record(_)
                                        if !effect.repeatable
                                            && matches!(
                                                input,
                                                Input::Verb(..) | Input::Issue(..) | Input::Call(_)
                                            ) =>
                                    {
                                        commonfabric_core_exec::outbox::native::Request::of_handler(
                                            payload,
                                        )
                                        .ok_or(ReasonClass::Invalid)?
                                        .bytes
                                    }
                                    Value::Record(_) => {
                                        let Input::Demand(_, activation) = input else {
                                            return Err(ReasonClass::Unsupported(
                                                Unsupported::Service,
                                            )
                                            .into());
                                        };
                                        if id.0 != activation.id.0
                                            || entry.label != payload.label
                                                && entry.label != labels.public()
                                            || event.target != activation.site.target().encode()
                                        {
                                            return Err(ReasonClass::Invalid.into());
                                        }
                                        let bytes;
                                        (bytes, replay_key) =
                                            activation.payload(payload, &labels)?;
                                        bytes
                                    }
                                    _ if matches!(input, Input::Demand(..)) => {
                                        return Err(ReasonClass::Invalid.into());
                                    }
                                    Value::Bytes(v) => v.0.clone(),
                                    Value::Text(v) => v.index_key().to_vec(),
                                    _ => return Err(ReasonClass::Invalid.into()),
                                }
                            },
                            replay_key,
                            // RULING-PENDING(IDENT-26) A declared read bound
                            // must admit the payload before it can bound writes.
                            request_label: if let Some(rule) = rule
                                && let RulePrincipal::Writer {
                                    ceiling: Some(policy),
                                    agent: true,
                                    ..
                                } = plan.rules[&rule].principal
                            {
                                let bound = world
                                    .policies
                                    .get(&policy)
                                    .ok_or_else(|| Unprepared::fault("writer ceiling"))?;
                                // Compare the two labels in their own dictionary. Neither
                                // the value nor its ceiling can carry a remote policy here.
                                let mut comparison =
                                    commonfabric_core_kernel::LabelDictionary::new();
                                let mut portable = |l: &commonfabric_core_kernel::TimedLabel| {
                                    let shape = labels.resolve(l).map_err(Unprepared::fault)?;
                                    let value = super::bindings::portable(shape)
                                        .ok_or_else(|| Unprepared::fault("writer label"))?;
                                    comparison.intern(value).map_err(Unprepared::fault)
                                };
                                let actual = portable(&disclosed[&index])?;
                                let ceiling = portable(bound)?;
                                commonfabric_core_exec::Refusal::checked(
                                    comparison
                                        .check_write(&actual, &ceiling)
                                        .map_err(Unprepared::fault)?,
                                )?;
                                class_in(&labels, bound)?
                            } else {
                                // The label of a request says who may read it, and
                                // the pattern stores nothing with it.
                                let shape = labels.resolve(&disclosed[&index]);
                                let shape = shape.map_err(Unprepared::fault)?;
                                stage(shape)?
                            },
                            // Connectors compare this with the clock.
                            expires_at_ms: event
                                .admitted_at_ms
                                .min(request_time)
                                .checked_add(service.lifetime.as_millis() as i64)
                                .ok_or(ReasonClass::Invalid)?,
                            response_role,
                            response_plan: (at != 0).then_some(installed.hash.0),
                            response_target: EventTarget {
                                instance,
                                handler: effect.receiver.0,
                                owning_row: match input {
                                    Input::Issue(_, _, (marker, _), ..)
                                        if rule.is_some_and(|rule| rule.0 == id.0) =>
                                    {
                                        Some(marker)
                                    }
                                    _ => None,
                                },
                            },
                        });
                        *ordinal += 1;
                    }
                    Change::CreateInstance { .. } => {
                        return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
                    }
                    Change::Collection(_) => {
                        return Err(ReasonClass::Unsupported(Unsupported::Linked).into());
                    }
                    Change::SendMember(..) => {
                        let outgoing = self.outgoing(
                            actor,
                            peer,
                            installed,
                            &run,
                            entry,
                            &given,
                            world,
                            &effects.external,
                            prefix.is_some(),
                            &mut labels,
                        )?;
                        if let Some(call) = outgoing {
                            leaving.push((call, runs, entry.label.clone()));
                        } else {
                            pending.push_back((at, entry.clone()));
                        }
                    }
                    Change::Send(..) | Change::SendVerb(..) => {
                        return Err(ReasonClass::Unsupported(Unsupported::Call).into());
                    }
                }
            }
            let mut remember =
                |address: &commonfabric_core_exec::runtime::collaborative::Address,
                 value: &commonfabric_core_exec::Datum|
                 -> Result<(), Unprepared> {
                    let (key, column) = address;
                    let relation = &plan.relations[&key.relation];
                    let encoded = client::encode_field(plan, relation.fields[column].ty.ty, value)?;
                    if let Some(at) = state.get(key) {
                        let field = crate::exec_core::collaborative::field(plan, address);
                        if !effects.part_text.iter().any(|part| part.field == field) {
                            let value = commonfabric_core_store::instances::Labeled {
                                value: encoded,
                                label: class_in(&labels, &value.label)?,
                            };
                            let partition = if relation.scope == Scope::PerUser {
                                policy.partition
                            } else {
                                0
                            };
                            effects.part_text.push(super::compose::PartText {
                                field,
                                plan: plan.clone(),
                                row: at.text_seed(field, partition, &value),
                            });
                        }
                    } else {
                        let field = crate::exec_core::collaborative::field(plan, address);
                        let place = (field.relation, field.row, field.field);
                        originals.entry(place).or_insert(encoded);
                    }
                    Ok(())
                };
            for entry in &run.changes {
                use commonfabric_core_exec::runtime::collaborative::TextWrite;
                let Some(write) = &entry.text else { continue };
                let (Change::Set(key, ..) | Change::Create(key, _)) = &entry.change else {
                    return Err(ReasonClass::Invalid.into());
                };
                if plan.relations[&key.relation].scope == Scope::PerSession {
                    continue;
                }
                match (&entry.change, write) {
                    (Change::Set(key, field, _), TextWrite::Edit(_)) => {
                        if installed.branch.is_some() {
                            return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
                        }
                        let initial = world
                            .rows
                            .get(key)
                            .and_then(|r| r.fields.get(field))
                            .ok_or(ReasonClass::Invalid)?;
                        remember(&(key.clone(), *field), initial)?;
                    }
                    (Change::Set(key, field, value), TextWrite::Position { source, .. }) => {
                        // A range can be the first write of a part. The mapper
                        // needs its default text and the row holding its offsets.
                        if state.contains_key(&source.0) {
                            let initial = world
                                .rows
                                .get(&source.0)
                                .and_then(|r| r.fields.get(&source.1))
                                .ok_or(ReasonClass::Invalid)?;
                            remember(source, initial)?;
                        }
                        if *key != source.0 && state.contains_key(key) {
                            remember(&(key.clone(), *field), value)?;
                        }
                    }
                    _ => {}
                }
            }
            let class = |label: &_| class_in(&labels, label);
            commonfabric_core_exec::runtime::apply_rows_tracking_order(
                world,
                &run.changes,
                &policy.partition.to_le_bytes(),
                |key| {
                    changed.entry(key.clone()).or_default().insert(declared);
                },
            );
            for entry in &run.changes {
                use commonfabric_core_exec::runtime::collaborative::durable;
                let (Change::Set(key, ..) | Change::Create(key, _)) = &entry.change else {
                    continue;
                };
                if entry.text.is_none()
                    || plan.relations[&key.relation].scope == Scope::PerSession
                    || !world.rows.contains_key(key)
                    || installed.branch.is_some()
                {
                    continue;
                }
                let check = super::cursor::check_loads();
                if check {
                    let shape = labels.resolve(&entry.label).map_err(Unprepared::fault)?;
                    effects.edit_labels.push(shape.clone());
                }
                durable::prepare(
                    entry,
                    |address| Ok(crate::exec_core::collaborative::field(plan, address)),
                    |label| {
                        if check {
                            let shape = labels
                                .resolve(label)
                                .map_err(|_| binding::Error::Format("Missing text label"))?;
                            effects.edit_labels.push(shape.clone());
                        }
                        class(label).map_err(|_| binding::Error::Format("Missing text class"))
                    },
                    |write| {
                        edits.push((at, write));
                        Ok(())
                    },
                )
                .map_err(Unprepared::fault)?;
            }
            let ran = std::mem::take(&mut run.changes);
            changes.extend_from_slice(&ran);
            // Another instance of the event can share a list with this one.
            if !alone || !pending.is_empty() {
                let own = &participants[at];
                let ran: Vec<_> = ran.into_iter().filter_map(|e| own.made(e)).collect();
                for (index, part) in participants.iter_mut().enumerate() {
                    if index != at {
                        part.learn(&ran, &mut labels).map_err(Unprepared::fault)?;
                    }
                }
                made.extend(ran);
            }

            let Some((from, entry)) = pending.pop_front() else {
                break;
            };
            let sent = deliver::Sent {
                from,
                entry: &entry,
                made: &made,
                created: &effects.children,
                classes: &classes,
                staged: &staged_labels.borrow(),
            };
            let called = match self.deliver(&calls, &mut participants, &sent, &mut labels, fuel)? {
                Delivered::Ran(called) => *called,
                Delivered::Reload => return again(true, decided),
                Delivered::Refused(refusal, seen) => {
                    let observation = joined(observation, seen);
                    return failed(
                        match observation {
                            Some(_) => refusal,
                            None => Disposition::Undisclosed,
                        },
                        observation,
                    );
                }
            };
            // The outcome says that each called verb committed too.
            observation = joined(observation, called.observation);
            if observation.is_none() || matches!(called.disposition, Disposition::Undisclosed) {
                disposition = Disposition::Undisclosed;
                observation = None;
            }
            seen.replace(Some(observation.clone()));
            together
                .ran(&called.run, &labels)
                .map_err(Unprepared::fault)?;
            fuel = fuel.saturating_sub(called.run.fuel_used.max(1));
            required = required.max(called.role);
            given = called.given;
            run = called.run;
            (at, handler, direct) = (called.at, called.handler, false);
            runs += 1;
            let part = &mut participants[at];
            let state = &part.state;
            let plan = &part.installed.plan;
            let left = part
                .tab
                .record(plan, handler, &mut run, |key| state.contains_key(key));
            apply_rows(&mut part.world, left, &part.policy.partition.to_le_bytes());
        }
        if let Some(decided) = together.missing(&mut labels).map_err(Unprepared::fault)? {
            // The second run gives every handler the label of all of them.
            if together_label.is_some() {
                return Err(Unprepared::fault(
                    "A change does not carry what the event's handlers read",
                ));
            }
            return again(full, Some(&decided));
        }
        // These show that none of the other handlers failed.
        if sends && let Some((_, label)) = &mut effects.issue_result {
            *label = label.join(&together.others(0));
        }
        let members = match self.live {
            Some(live) if used_space && !leaving.is_empty() => Some(members_label(live)),
            _ => None,
        };
        for (mut call, number, label) in leaving {
            let known = labels.resolve(&label).map_err(Unprepared::fault)?;
            let others = together.others(number);
            let others = super::bindings::portable(&others)
                .ok_or_else(|| Unprepared::fault("call label"))?;
            // A clause of the call's own label can be left out where the call goes back
            // to the space that it names.
            let others = others.confidentiality.into_iter();
            let missing = others.filter(|clause| !known.confidentiality().contains(clause));
            call.add(&missing.collect::<Vec<_>>());
            if let Some(members) = &members {
                call.add(&members.confidentiality);
            }
            effects.calls.push(call);
        }
        if let Some(ui) = &installed.ui {
            // The page keeps the rows of its lists itself. Only the fields that a
            // tab has once take part in what the server shows.
            let part = &participants[0];
            let owner = (part.instance, part.policy.partition);
            let edits = part.tab.edits(&installed.plan, owner, &labels)?;
            ui.edits.replace(edits);
            ui.returned.take();
        }
        let shown = disclosed(&disposition, &observation);
        // An event on a branch and its replay leave nothing in a tab.
        let gives_back = from_tab && !self.replaying && installed.branch.is_none();
        for (index, part) in participants.iter().enumerate().filter(|_| gives_back) {
            let own = index == 0;
            let plan = &part.installed.plan;
            let owner = (part.instance, part.policy.partition);
            if !own || drawn_by_server || part.tab.called() {
                let fields = part.tab.kept(plan, owner, &labels)?;
                let space = self
                    .core
                    .ok_or_else(|| Unprepared::fault("Missing event context"))?
                    .space_id();
                let mount = (space, part.instance, part.installed.hash);
                let lists = part.tab.changed_lists(owner);
                effects
                    .session
                    .lists
                    .extend(lists.into_iter().map(|id| (mount, id)));
                let given = part.tab.given(owner).into_iter();
                effects
                    .session
                    .given
                    .extend(given.map(|field| (mount, field)));
                if !fields.is_empty() {
                    effects.session.fields.insert(mount, fields);
                }
            }
            if !shown {
                continue;
            }
            let named = peer.is_some_and(|peer| peer.verified.called_values);
            let told = peer.map_or(client::Told::Nothing, |peer| match &peer.verified {
                // An older browser cannot read what a call left.
                _ if !own && !named => client::Told::Nothing,
                session => session.told(),
            });
            let told = (told, named);
            let changes = match part.tab.left(plan, &part.world, owner, told, &mut labels) {
                Ok(changes) => changes,
                Err(class) => {
                    let reason = call::Reason::from_class(class)
                        .ok_or_else(|| Unprepared::fault("Missing tab reason"))?;
                    return refuse(reason, &disposition, &observation);
                }
            };
            if own {
                if let Some(ui) = &installed.ui {
                    ui.returned.replace(changes);
                }
            } else if let Some(mut changes) = changes.filter(|changes| !changes.is_empty()) {
                // The caller has these values from another instance, so they tell
                // that it exists. Each read by another instance adds this label
                // again.
                changes.add_confidentiality(&part.installed.existence.confidentiality);
                effects.called.push(super::compose::Called {
                    instance: part.instance,
                    plan: part.installed.hash,
                    changes,
                });
            }
        }
        // A called handler can read additional sources. Record each cut once, in
        // log order, before the directory releases its reservations.
        let mut basis = self
            .notes
            .observed
            .borrow()
            .iter()
            .map(|(&space, observed)| (space, observed.basis.clone()))
            .collect::<BTreeMap<_, _>>();
        for (&space_id, turn) in self.notes.sources.borrow().iter() {
            if let Some(live) = turn.slot.live.as_ref()
                && let std::collections::btree_map::Entry::Vacant(slot) = basis.entry(space_id)
            {
                let head = live
                    .reader
                    .borrow_mut()
                    .read(|s| s.image_positions())
                    .map_err(|_| ReasonClass::Unavailable)?;
                slot.insert(commonfabric_core_store::log::RemoteBasisEntry {
                    space_id,
                    generation: live.generation,
                    position: head.batch,
                });
            }
        }
        effects.basis = basis.into_values().collect();
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let mut space = first_rows;
        let mut personal = BTreeMap::new();
        let mut placed = BTreeMap::<(RelationKey, [u8; 32]), Placed>::new();
        let mut not_kept = vec![];
        let mut written = vec![];
        for part in &mut participants {
            written.push((
                std::mem::take(&mut part.changed),
                std::mem::take(&mut part.contextual),
            ));
        }
        for (at, (part, (mut changed, mut contextual))) in
            participants.iter().zip(written).enumerate()
        {
            let Participant {
                instance,
                installed,
                policy,
                configured,
                world,
                borrowed,
                external_fields,
                lenders,
                origins,
                state,
                ..
            } = part;
            let (instance, installed, configured) = (*instance, &**installed, *configured);
            let plan = &installed.plan;
            let class = |label: &_| class_in(&labels, label);
            for (&relation, &start) in &world.append_positions {
                if part.seeks.keys().any(|(r, _)| *r == relation) {
                    continue;
                }
                let next = changed
                    .keys()
                    .filter(|key| key.relation == relation)
                    .filter_map(|key| world.row_order.get(key).map(|position| position.0))
                    // An event can edit an earlier row and skip its conditional append.
                    .filter(|&position| position >= start)
                    .max()
                    .and_then(|last| last.checked_add(1));
                if let Some(next) = next {
                    let key = RelationKey {
                        lineage: plan.header.lineage,
                        relation,
                    };
                    let owner = owner(instance, actor.0, plan.relations[&relation].scope);
                    effects.positions.push(((key, owner), next));
                }
            }
            let relation_key = |relation| RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            let mut branch_rows = if let Some((view, _)) = &installed.branch {
                let clearance = crate::describe::clearance_at(
                    actor,
                    &classes,
                    event.admitted_at_seconds(),
                    None,
                );
                let keys = changed
                    .keys()
                    .map(|k| (relation_key(k.relation), *k.id.as_bytes()))
                    .filter(|&(relation, id)| contextual.get(relation, id).is_none());
                let rows = self
                    .core
                    .ok_or(ReasonClass::Invalid)?
                    .branch_rows(actor, view.branch_id, &clearance, keys)
                    .map_err(|_| ReasonClass::NotFound)?;
                for (key, row) in rows {
                    contextual.insert(key, row);
                }
                Some(contextual)
            } else {
                None
            };
            // A session override on an existing shared occurrence leaves the
            // durable row and its space position untouched.
            let overrides = !plan.interface.field_scopes.is_empty();
            let singletons: std::collections::BTreeSet<_> =
                policy.inputs.values().map(|f| f.relation).collect();
            // A link or a session supplies a labeled value without a local
            // history. Keep the ordinary record and clear any previous binding.
            // A position that this event already cleared needs no source row.
            let mut sources = BTreeMap::<_, std::collections::BTreeSet<_>>::new();
            edits.retain(|(from, write)| {
                use commonfabric_core_exec::runtime::collaborative::durable::Write;
                if *from != at {
                    return true;
                }
                let Write::Position(field, version, anchor) = write else {
                    return true;
                };
                let address = |field: &commonfabric_core_store::sequencer::text::Field| {
                    let key = commonfabric_core_exec::RowKey {
                        relation: field.relation.relation,
                        id: Id::from_bytes(field.row),
                    };
                    (key, FieldId(field.field))
                };
                let source = address(field);
                let column = FieldUse {
                    relation: source.0.relation,
                    field: source.1,
                };
                if world.positions.get(&address(&anchor.holder)) != Some(&source)
                    || external_fields.contains(&column)
                    || borrowed.contains_key(&column.relation)
                    || world.borrowed_text.contains_key(&source)
                    || plan.interface.field_scopes.contains_key(&column)
                    || plan.relations[&column.relation].scope == Scope::PerSession
                {
                    return false;
                }
                if *version == 0
                    && singletons.contains(&column.relation)
                    && !changed.contains_key(&source.0)
                {
                    // The seed needs the role of the handler that wrote the position.
                    let holder = changed.get(&address(&anchor.holder).0);
                    let declared = holder.cloned().unwrap_or_else(|| [None].into());
                    sources.entry(source).or_default().extend(declared);
                }
                true
            });
            // A singleton's default text can exist only in the loaded image.
            // Its first stored position needs a durable source even when the
            // position belongs to a different row. Use the ordinary row writer
            // so ownership, partition, and label checks apply to the seed too.
            for (source, declared) in sources {
                let field = crate::exec_core::collaborative::field(plan, &source);
                let stored = if let Some(row) =
                    prefix.and_then(|rows| rows.get(&(field.relation, field.row)))
                {
                    row.fields.contains_key(&field.field)
                } else {
                    self.reader
                        .borrow_mut()
                        .read(|s| {
                            Ok(s.get(field.relation, &field.row)?
                                .is_some_and(|row| row.fields.contains_key(&field.field)))
                        })
                        .map_err(|_| ReasonClass::Unavailable)?
                };
                if !stored {
                    changed.entry(source.0).or_default().extend(declared);
                }
            }
            let mut written = std::collections::BTreeSet::new();
            let mut created = std::collections::BTreeSet::new();
            for entry in &part.changes {
                match &entry.change {
                    Change::Set(key, field, _) => {
                        written.insert((key, *field));
                    }
                    Change::Create(key, _) => {
                        created.insert(key);
                    }
                    _ => {}
                }
            }
            let wished = super::wish_columns(plan, installed.lock.as_deref());
            let fresh = effects
                .children
                .iter()
                .any(|child| child.id().as_bytes() == &instance);
            let missing = if fresh {
                let stored = self
                    .reader
                    .borrow_mut()
                    .read(|s| Ok(s.relations()))
                    .map_err(|_| ReasonClass::Unavailable)?;
                plan.relations
                    .keys()
                    .copied()
                    .map(relation_key)
                    .filter(|key| !stored.contains(key))
                    .collect::<std::collections::BTreeSet<_>>()
            } else {
                Default::default()
            };
            let mut tables = BTreeMap::new();
            let refused = |relation, field, missing| {
                let what = lent::Lack::Own(missing);
                self.report_refused((instance, installed), (relation, field), what);
            };
            for (k, declared) in changed {
                // Each handler that changed the row needs the role that it declares.
                let role_for = |scope| declared.iter().filter_map(|d| needed_role(scope, *d)).max();
                let lender = match lenders.get(&k.relation) {
                    Some(Ok(lender)) => Some(lender),
                    Some(Err(reason)) => {
                        refused(
                            k.relation,
                            None,
                            "the instance that owns the list is not available, or its rules do \
                         not resolve for the person who writes",
                        );
                        return Err(reason.clone());
                    }
                    None if borrowed.contains_key(&k.relation) => {
                        refused(
                            k.relation,
                            None,
                            "a rule, a member event or a branch cannot write to a list of another \
                         instance yet",
                        );
                        return Err(ReasonClass::Unsupported(Unsupported::Linked).into());
                    }
                    None => None,
                };
                // The owner of a lent list says how its rows are stored. The values have
                // the types of the plan that ran.
                let known = &plan.relations[&k.relation];
                let holder = lender.map_or(&**plan, |lender| &*lender.installed.plan);
                let created = created.contains(&k);
                // An instance called before the creator can have placed the
                // row with less than its creator gave it.
                let set = |field: FieldId| created || written.contains(&(&k, field));
                let relation = relation_key(k.relation);
                let def = &holder.relations[&k.relation];
                if let Some(at) = state.get(&k) {
                    if let Some(minimum) = role_for(def.scope)
                        && access.is_none_or(|role| role < minimum)
                    {
                        return refuse(
                            call::Reason::missing_role(access, minimum),
                            &disposition,
                            &observation,
                        );
                    }
                    let row = world.rows.get(&k).ok_or(ReasonClass::NotFound)?;
                    for (&field, datum) in &row.fields {
                        if !set(field) {
                            continue;
                        }
                        let column = FieldUse {
                            relation: k.relation,
                            field,
                        };
                        let value = commonfabric_core_store::instances::Labeled {
                            label: class(&datum.label)?,
                            value: client::encode_field(plan, known.fields[&field].ty.ty, datum)?,
                        };
                        if def.scope != Scope::PerSession {
                            effects.parts.push((
                                at.owner,
                                at.column(&column),
                                at.lineage,
                                at.instance,
                                plan.header.lineage,
                            ));
                        }
                        match def.scope {
                            Scope::PerSpace => {
                                space = true;
                                overlay.parts.insert((at.instance, 0));
                                effects.shared_state.push((
                                    at.lineage,
                                    at.column(&column),
                                    at.owner,
                                    value,
                                ));
                            }
                            Scope::PerUser => {
                                let (page, configured) =
                                    parent.as_ref().ok_or(ReasonClass::NotFound)?;
                                personal.insert(at.instance, (&***page, *configured));
                                overlay.parts.insert((at.instance, policy.partition));
                                effects.personal_state(
                                    at.instance,
                                    (at.lineage, at.column(&column), at.owner, value),
                                );
                            }
                            Scope::PerSession => {
                                let space = self
                                    .core
                                    .ok_or_else(|| Unprepared::fault("Missing event context"))?
                                    .space_id();
                                let column = at.tab(space, &column);
                                effects.session.columns.insert(column, value);
                            }
                        }
                    }
                    continue;
                }
                // A personal or tab column has a separate destination. Leave the
                // shared occurrence untouched unless this event also writes it.
                let columns_only = overrides
                    && def.scope == Scope::PerSpace
                    && part
                        .changes
                        .iter()
                        .any(|entry| matches!(&entry.change, Change::Set(row, ..) if row == &k))
                    && part.changes.iter().all(|entry| match &entry.change {
                        Change::Set(row, field, _) if row == &k => matches!(
                            holder.interface.field_scopes.get(&FieldUse {
                                relation: k.relation,
                                field: *field
                            }),
                            Some(Scope::PerSession | Scope::PerUser)
                        ),
                        Change::Create(row, _)
                        | Change::Remove(row)
                        | Change::MoveAfter(row, _) => row != &k,
                        _ => true,
                    });
                let partition = match def.scope {
                    Scope::PerSpace => {
                        space |= !columns_only;
                        0
                    }
                    Scope::PerUser => {
                        personal.insert(instance, (holder, configured));
                        policy.partition
                    }
                    Scope::PerSession => {
                        return Err(ReasonClass::Unsupported(Unsupported::TabValue).into());
                    }
                };
                let id = *k.id.as_bytes();
                if fresh && lender.is_none() && !columns_only {
                    effects.changed_seeds.insert((relation, id));
                }
                // A borrower finds shared rows by the lending instance. A
                // configured page keys only its personal rows by author.
                let configured = configured && lender.is_none();
                let owner = if configured && def.scope == Scope::PerUser {
                    actor.0
                } else {
                    let instance = lender.map_or(instance, |lender| lender.instance);
                    owner(instance, actor.0, def.scope)
                };
                // An instance that owns a list and one that it lends the list to can
                // both change a row of it. Each knows what the other did.
                let earlier = placed.get(&(relation, id));
                let previous = if let Some(place) = earlier {
                    let Some(at) = place.at else {
                        continue;
                    };
                    Some(overlay.upserts[at].1.clone())
                } else if let Some(row) = prefix.and_then(|rows| rows.get(&(relation, id))) {
                    Some(row.clone())
                } else if fresh && lender.is_none() {
                    None
                } else if let Some(rows) = &mut branch_rows {
                    rows.remove(relation, id)
                } else if let Some(found) =
                    sought.take_if(|found| found.0 == relation && found.1.id == id)
                {
                    Some(found.1)
                } else {
                    self.reader
                        .borrow_mut()
                        .read(|s| s.get(relation, &id))
                        .map_err(|_| ReasonClass::Unavailable)?
                };
                if previous.as_ref().is_some_and(|r| {
                    (r.owner != owner && !(configured && def.scope == Scope::PerSpace))
                        || r.partition != partition
                }) {
                    return Err(ReasonClass::NotFound.into());
                }
                if !columns_only
                    && let Some(minimum) = role_for(def.scope)
                    && access.is_none_or(|role| role < minimum)
                {
                    return refuse(
                        call::Reason::missing_role(access, minimum),
                        &disposition,
                        &observation,
                    );
                }
                let former = match earlier {
                    Some(place) => place.former,
                    None => previous
                        .as_ref()
                        .map(|row| (row.owner, super::position(row))),
                };
                let Some(row) = world.rows.get(&k) else {
                    let place = placed.entry((relation, id)).or_default();
                    // `learn` told every instance of the event that the row is gone,
                    // so none of them has placed it.
                    place.at = None;
                    if let Some(former) = former {
                        effects.left.insert((relation, id), former);
                        if !holder.sub_plans.is_empty()
                            || (def.scope == Scope::PerSpace
                                && holder.interface.field_scopes.iter().any(|(column, scope)| {
                                    column.relation == k.relation && *scope == Scope::PerUser
                                }))
                        {
                            effects.removed_owners.push(k.id);
                        }
                        overlay.deletes.push((relation, id))
                    }
                    continue;
                };
                let public = self.application.public;
                // A write to a row of another instance changes only what it sets. The rest
                // can hold values and labels that this plan does not know.
                let changes_lent = previous.is_some() && (lender.is_some() || earlier.is_some());
                let mut stored = previous.unwrap_or_else(|| Row {
                    id,
                    owner,
                    partition,
                    issuer: matches!(def.kind, RowKind::Statement { .. }).then_some(actor.0),
                    labels: binding::RowLabels {
                        declared: public,
                        derived: public,
                        existence: public,
                        link: public,
                        integrity: public,
                    },
                    expiry: None,
                    version: 0,
                    occurrence: None,
                    fields: Default::default(),
                    field_labels: Default::default(),
                    reference_labels: Default::default(),
                    visibility: Default::default(),
                });
                stored.occurrence = world
                    .row_order
                    .get(&k)
                    .map(|(i, _)| i.to_be_bytes().to_vec());
                if let Some(former) = former
                    && former.1 != super::position(&stored)
                {
                    effects.left.insert((relation, id), former);
                }
                // The store takes a row without a required value only if it has a
                // label for it. The value then comes from a wish or from a field of
                // another instance, or it came from there when the row was written.
                let elsewhere: std::collections::BTreeSet<u32> = def
                    .fields
                    .keys()
                    .filter(|_| singletons.contains(&k.relation))
                    .filter(|field| {
                        let column = FieldUse {
                            relation: k.relation,
                            field: **field,
                        };
                        external_fields.contains(&column)
                            || wished.contains(&column)
                            || !stored.fields.contains_key(&field.0)
                                && stored.field_labels.contains_key(&field.0)
                    })
                    .map(|field| field.0)
                    .collect();
                if !changes_lent {
                    stored.rewrite(known, created);
                    stored.labels.existence = class(&row.existence)?;
                }
                for (&field, v) in &row.fields {
                    if changes_lent && !set(field) {
                        continue;
                    }
                    let column = FieldUse {
                        relation: k.relation,
                        field,
                    };
                    if external_fields.contains(&column) {
                        if set(field) {
                            refused(
                                k.relation,
                                Some(field),
                                "it is linked to a field of another instance, and such a write \
                             does not reach that instance yet",
                            );
                            return Err(ReasonClass::Unsupported(Unsupported::Linked).into());
                        }
                        stored.fields.remove(&field.0);
                        stored.field_labels.remove(&field.0);
                        stored.reference_labels.remove(&field.0);
                        continue;
                    }
                    if def.scope == Scope::PerSpace
                        && let Some(scope) = holder.interface.field_scopes.get(&column)
                        && *scope != Scope::PerSpace
                    {
                        // The shared occurrence stores only the declared default.
                        let def = &def.fields[&field];
                        let default = columns::default(holder, def)?;
                        let written = written.contains(&(&k, field));
                        if written || created {
                            let value = commonfabric_core_store::instances::Labeled {
                                value: columns::encode(plan, &known.fields[&field], v)?,
                                label: class(&v.label)?,
                            };
                            // Everyone reads the default, so a new row that has it
                            // needs no value of its creator.
                            let unchanged = !written && value.value == default;
                            match scope {
                                _ if unchanged && value.label == stored.labels.existence => {}
                                Scope::PerUser if installed.branch.is_none() => {
                                    let destination = lender.map_or(instance, |l| l.instance);
                                    personal.insert(
                                        destination,
                                        (holder, lender.map_or(configured, |l| l.configured)),
                                    );
                                    overlay
                                        .personal_columns
                                        .push(((relation, id), policy.partition));
                                    effects.flag(destination, holder, &k, &column, value)
                                }
                                // A replay has no tab of the original writer.
                                Scope::PerSession
                                    if installed.branch.is_none()
                                        && self.core.is_some()
                                        && lender.is_none()
                                        && matches!(
                                            input,
                                            Input::Verb(_, _, _, Origin::Live(_))
                                        )
                                        && peer.is_some() =>
                                {
                                    effects.session.columns.insert(
                                        (
                                            self.core
                                                .ok_or_else(|| {
                                                    Unprepared::fault("Missing event context")
                                                })?
                                                .space_id(),
                                            instance,
                                            installed.hash,
                                            id,
                                            column.clone(),
                                        ),
                                        value,
                                    );
                                }
                                // Here nobody can have a value of their own. The
                                // row's own label, which the default gets, has the
                                // confidentiality of every value in the `push`.
                                _ if unchanged => {}
                                _ if installed.branch.is_some() => {
                                    return Err(
                                        ReasonClass::Unsupported(Unsupported::Branch).into()
                                    );
                                }
                                _ => {
                                    if lender.is_some() {
                                        refused(
                                            k.relation,
                                            Some(field),
                                            "a PerSession field of a list that another instance \
                                         owns cannot be written yet",
                                        );
                                    }
                                    return Err(
                                        ReasonClass::Unsupported(Unsupported::TabValue).into()
                                    );
                                }
                            }
                        }
                        let existence = stored.labels.existence;
                        columns::share(
                            (field, def),
                            (&mut stored.fields, &mut stored.field_labels),
                            &mut stored.reference_labels,
                            default,
                            existence,
                        );
                        continue;
                    }
                    // A removed row reads as absent (DATA-15). A stored pattern
                    // reference can also be unavailable. Keep either reference
                    // until the event writes the field.
                    if !set(field) && stored.has_stored(field.0, def.fields[&field].ty.optional) {
                        continue;
                    }
                    stored.fields.remove(&field.0);
                    stored.reference_labels.remove(&field.0);
                    stored.field_labels.insert(field.0, class(&v.label)?);
                    if let Some(original) = originals.get(&(relation, id, field.0)) {
                        stored.fields.insert(field.0, original.clone());
                        continue;
                    }
                    // An optional field holds what the handler wrote as `Some`.
                    let content = match &*v.value {
                        Value::Some(content) => content,
                        _ => v,
                    };
                    if let Value::Reference(commonfabric_core_exec::Reference::Pattern {
                        use_id,
                        bindings,
                    }) = &*content.value
                    {
                        let own = (&**installed.plan, Id::from_bytes(instance));
                        let reference = origins
                            .find(*use_id, bindings, own)
                            .ok_or(ReasonClass::Invalid)?;
                        if let Some(digest) = reference.digest {
                            let digest = commonfabric_core_store::schema::Value::Ref(digest);
                            stored.fields.insert(field.0, digest);
                            continue;
                        }
                        // The store of the space gets no reference from a branch.
                        if installed.branch.is_some() {
                            return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
                        }
                        let source = match reference.supplier == Id::from_bytes(instance) {
                            true => installed,
                            false => participants
                                .iter()
                                .find(|p| Id::from_bytes(p.instance) == reference.supplier)
                                .map_or(installed, |p| &*p.installed),
                        };
                        let config = super::pattern::Configuration::new(
                            self.live
                                .ok_or_else(|| Unprepared::fault("Missing event context"))?,
                            peer.ok_or_else(|| Unprepared::fault("Missing event context"))?,
                            source,
                            &reference,
                            |label| class(label).ok(),
                        )
                        .ok_or(ReasonClass::Invalid)?;
                        stored.fields.insert(field.0, config.value()?);
                        effects.patterns.push((plan.header.lineage, config));
                    } else if !matches!(*v.value, Value::Undefined) {
                        stored.fields.insert(
                            field.0,
                            client::encode_field(plan, known.fields[&field].ty.ty, v)?,
                        );
                    }
                }
                if columns_only {
                    continue;
                }
                super::label_absent(def, &mut stored, |field| {
                    let column = FieldUse {
                        relation: k.relation,
                        field,
                    };
                    let own = def.scope == Scope::PerSpace
                        && holder
                            .interface
                            .field_scopes
                            .get(&column)
                            .is_some_and(|s| *s != def.scope);
                    elsewhere.contains(&field.0) || own
                });
                let layout = match tables.entry(relation) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e)
                        if missing.contains(&relation) =>
                    {
                        e.insert(layout::Layout::new_table(relation, plan)?)
                    }
                    std::collections::btree_map::Entry::Vacant(e) => {
                        let plans = installed
                            .branch
                            .is_none()
                            .then_some(&self.application.plans);
                        let mut reader = self.reader.borrow_mut();
                        e.insert(layout::Layout::load(
                            &mut reader,
                            plans,
                            relation,
                            (plan, installed.hash),
                        )?)
                    }
                };
                // A caller learns of a dropped value only if this event wrote it
                // and the caller may read it (CALL-31). The delivery of the outcome
                // checks the row and adds the name. It does not have the label, so a
                // value with a time limit is not reported: the time can pass before.
                if let Input::Verb(peer, ..) = input {
                    let wrote = |field| {
                        part.changes.iter().any(|entry| match &entry.change {
                            Change::Set(row, f, _) => *row == k && *f == field,
                            Change::Create(row, _) => *row == k,
                            _ => false,
                        })
                    };
                    let lost = layout.dropped(&stored).filter(|field| {
                        if !wrote(*field) {
                            return false;
                        }
                        let time = event.admitted_at_seconds();
                        let limit = peer.verified.limit(
                            self.application.space_id,
                            &commonfabric_core_exec::roles::SpaceRoles::new(self.store.members()),
                        );
                        let clearance =
                            crate::describe::clearance_at(actor, &classes, time, limit.as_ref());
                        may_report_loss(
                            world.field_labels.get(&(k.relation, *field)),
                            row.fields.get(field),
                            &labels,
                            &clearance,
                        )
                    });
                    not_kept.extend(lost.map(|field| NotKept::Field {
                        plan: installed.hash.0,
                        relation: k.relation.0,
                        field: field.0,
                        row: id,
                    }));
                }
                let def = layout.fit(
                    known,
                    &mut stored,
                    |version| {
                        let lock = self.reader.borrow_mut().read(|s| s.source_lock(version));
                        lock.ok().flatten()
                    },
                    &self.application.unmatched,
                )?;
                let first = classes.next_class(0).map_err(Unprepared::fault)?;
                for &index in &layout.indexes {
                    let shape = {
                        let staged = staged_labels.borrow();
                        stored
                            .index_label(def, index, |id| {
                                classes
                                    .class_shape(id)
                                    .or_else(|| staged.get(id.checked_sub(first)? as usize))
                            })
                            .ok_or_else(|| Unprepared::fault("Missing event context"))?
                    };
                    stored.visibility.insert(index, stage(&shape)?);
                }
                match earlier.and_then(|place| place.at) {
                    Some(at) => overlay.upserts[at].1 = stored,
                    None => {
                        let at = Some(overlay.upserts.len());
                        placed.insert((relation, id), Placed { at, former });
                        overlay.upserts.push((relation, stored));
                    }
                }
            }
        }
        // A row that the event created and removed again has no text to change.
        let absent = |field: &commonfabric_core_store::sequencer::text::Field| {
            let place = placed.get(&(field.relation, field.row));
            place.is_some_and(|place| place.at.is_none() && place.former.is_none())
        };
        let edits = edits.into_iter().map(|(_, write)| write);
        effects.edits = edits
            .filter(|write| {
                use commonfabric_core_exec::runtime::collaborative::durable::Write;
                match write {
                    Write::Edit(field, ..) | Write::Clear(field) => !absent(field),
                    Write::Position(field, _, anchor) => !absent(field) && !absent(&anchor.holder),
                }
            })
            .collect();
        // Include all versions and user partitions of an owner's markers in
        // the deletion batch, so undo and log replay restore them together.
        let owners = overlay.deletes.iter().map(|(_, id)| *id).collect();
        // A rule inside a lent list is one of its owner's plan.
        let lent = participants.iter().flat_map(|p| p.lenders.values());
        let lent = lent.flatten().map(|lender| &**lender.installed.plan);
        // A new instance has no markers from an earlier event.
        let retained = participants.iter().filter(|p| {
            !effects
                .children
                .iter()
                .any(|child| child.id().as_bytes() == &p.instance)
        });
        let plans = retained.map(|p| &**p.installed.plan).chain(lent);
        let mut markers = std::collections::BTreeSet::new();
        for plan in plans {
            markers.extend(commonfabric_core_exec::firing::owned_markers(
                plan,
                &owners,
                |marker| {
                    self.reader
                        .borrow_mut()
                        .read(|s| s.scan_relation(marker))
                        .map_err(|_| ReasonClass::Invalid)
                },
            )?);
        }
        overlay.deletes.extend(markers);
        // The caller checks a personal rule's writes together with its marker.
        // The write of a called verb spends the allowance of its own instance.
        let with_marker = matches!(input, Input::Issue(_, rule, ..)
            if commonfabric_core_exec::firing::personal(&plan.rules[&rule].principal));
        if !access.is_some_and(Role::can_write) {
            for (&destination, &(holder, configured)) in &personal {
                if with_marker && destination == instance {
                    continue;
                }
                if !self
                    .reader
                    .borrow_mut()
                    .read(|snapshot| {
                        columns::fits_personal(
                            snapshot,
                            holder,
                            (destination, configured, actor),
                            &overlay.upserts,
                            &overlay.deletes,
                            effects.personal_columns(destination),
                        )
                    })
                    .map_err(Unprepared::fault)?
                {
                    return refuse(
                        call::Reason::limited(call::Limit::ValueBytes, binding::PERSONAL_BYTES),
                        &disposition,
                        &observation,
                    );
                }
            }
        }
        if let Disposition::Committed {
            positions: next, ..
        } = &mut disposition
        {
            next.space = positions.space
                + u64::from(
                    space || installed.branch.is_some() || !effects.space_changes.is_empty(),
                );
            next.user = (!personal.is_empty()).then(|| positions.user.unwrap_or_default() + 1);
        }
        if !effects.space_changes.is_empty() {
            let previous = self
                .core
                .ok_or(ReasonClass::Unavailable)?
                .membership_position();
            overlay
                .plane_records
                .push(PlaneRecord::Membership { previous });
        }
        if let Input::Verb(_, m, ..) = input {
            if let Some(claim) = claim {
                overlay
                    .plane_records
                    .push(PlaneRecord::ConsumedClaim { claim });
            }
            overlay.commit_decision = invocation(self.generation, m, disposition, true);
            overlay.commit_decision.record_invocation(observation);
            if let EventOutcome::Invocation { receipt, .. } = &mut overlay.commit_decision {
                receipt.not_kept = not_kept;
            }
        } else if let Input::Call(call) = input {
            overlay.commit_decision = calls::receipt(self.generation, call.key, disposition, true);
            overlay.commit_decision.record_invocation(observation);
        }
        if installed.branch.is_some() {
            for request in requests.drain(..) {
                overlay
                    .outbox
                    .push(commonfabric_core_store::sequencer::OutboxEntry {
                        idempotency_key: commonfabric_core_exec::outbox::idempotency_key(
                            &self.application.identity,
                            event.ingress,
                            request.site,
                            request.ordinal,
                        ),
                        sink: request.sink_id.to_vec(),
                        payload: request.payload_bytes,
                        label: request.request_label,
                        principal: request.person.0,
                        expires_at_ms: request.expires_at_ms,
                    });
            }
        }
        for part in participants {
            for (id, plan) in lent::written(part.lenders, &overlay) {
                let lineage = plan.plan.header.lineage;
                let owner = effects.list_owners.entry(lineage);
                owner.or_insert_with(|| (plan.plan.clone(), plan.hash));
                if id != instance && effects.lenders.iter().all(|(known, _)| *known != id) {
                    effects.lenders.push((id, plan));
                }
            }
            if let Runs::Called(plan) = part.installed
                && !effects
                    .children
                    .iter()
                    .any(|child| child.id().as_bytes() == &part.instance)
            {
                effects.destinations.push((part.instance, *plan));
            }
        }
        // An instance that is called and lends a list has one entry.
        let called = &effects.destinations;
        effects
            .lenders
            .retain(|(id, _)| called.iter().all(|(known, _)| known != id));
        effects.staged_labels = staged_labels.into_inner();
        if let Some(slot) = self.event_labels {
            slot.set(Some(Box::new(classes)));
        }
        Ok((overlay, requests, effects))
    }
}

struct Response {
    queued: QueuedEvent,
    /// The people whose events began the chains that wait for the answer. A person
    /// whose session had limits is named by these limits.
    causes: Vec<PrincipalId>,
    /// The random seeds of the events that can have made the request.
    acts: Vec<[u8; 32]>,
    target: EventTarget,
    result: ResponseEvent,
    request: commonfabric_core_store::outbox::Request,
}

impl Response {
    /// The first responses that are not stored yet, and whether there are more.
    /// A response to a plan that this build refuses stays pending and is passed
    /// over.
    fn pending(live: &Live) -> HostResult<(Vec<Self>, bool)> {
        // Only the durable internal event can reach a private receiver. Resolve
        // the plan through its causing batch, independent of any live socket.
        // One transaction writes an answer with its event, and one writes a
        // request with its batch, so every error here means a damaged store.
        // The next turn reads the rest again, so one turn reads only a few.
        const LIMIT: usize = 16;
        let store = live.core.store();
        let mut reader = store.reader()?;
        let mut replies = Vec::new();
        for pending in reader.read(pending_internal)? {
            let event = pending.event;
            let Some(result) = Outbox::lookup_response(store, event.ingress())? else {
                continue;
            };
            if replies.len() == LIMIT {
                return Ok((replies, true));
            }
            let request =
                Outbox::lookup(store, result.request_id)?.ok_or("Missing effect request")?;
            let target = event.target();
            if pending.causing_batch != Some(request.batch)
                || request.principal != event.principal()
                || target.instance != request.binding.instance
                || target.handler != request.binding.handler
                || target.owning_row != request.binding.owning_row
            {
                return Err("Mismatched effect response".into());
            }
            let (origin, floor) = reader.read(|s| {
                use commonfabric_core_store::log::{history_floor, read_batch};
                let generation = s.image_positions()?.generation;
                let origin = read_batch(s, generation, request.batch)?;
                Ok((origin, history_floor(s)?))
            })?;
            let mut causes = Vec::new();
            let mut acts = Vec::new();
            let plan_hash = match origin {
                Some(origin) => {
                    // One firing can ask for several readers. Each response
                    // belongs to the person on its request (EFFECT-23, EFFECT-28).
                    let page = page_request(request.repeatable, target.owning_row.as_ref());
                    // An event can call the instance that asks. Then the request
                    // states the plan, and an edit can share the batch.
                    let called = request.binding.plan;
                    let mut sources = origin.events.iter().filter(|source| {
                        source.outcome.applied()
                            && (page || source.principal == request.principal.0)
                            && (called.is_some() || source.target.starts_with(&target.instance))
                    });
                    let source = sources.next().ok_or("Invalid effect origin")?;
                    if called.is_none() && origin.events.len() > 1 {
                        return Err("Ambiguous effect batch".into());
                    }
                    for source in std::iter::once(source).chain(sources) {
                        causes.extend(store.request_causes(&source.random_seed)?);
                        acts.push(source.random_seed);
                    }
                    called.unwrap_or(source.plan_hash)
                }
                // Without its origin the answer has no plan to run in. No plan
                // has this hash, so the answer does not run and settles alone.
                None if request.batch < floor => [0; 32],
                None => return Err("Missing effect batch".into()),
            };
            let mut random_seed = [0; 32];
            getrandom::fill(&mut random_seed)?;
            let queued = QueuedEvent {
                ingress: event.ingress(),
                principal: event.principal().0,
                target: target.encode(),
                retry_key: None,
                plan_hash,
                arguments: vec![result.argument()?],
                evidence: None,
                // Set when the event runs, after those before it.
                admitted_at_ms: 0,
                random_seed,
                provenance: None,
            };
            if let Some(row) = &target.owning_row {
                causes.extend(store.request_causes(row)?);
            }
            let mut reply = Self {
                queued,
                causes,
                acts,
                target,
                result,
                request,
            };
            if !reply.waits(live)? {
                replies.push(reply);
            }
        }
        Ok((replies, false))
    }

    /// Finds the plan that settles the row of an answer whose own plan is
    /// gone. The row then shows an error, and its view can ask again.
    fn lose(&mut self, live: &Live) -> HostResult<Delayed> {
        let id = commonfabric_core_ir::identity::Id::from_bytes(self.target.instance);
        let Some(instance) = live.reader.borrow_mut().read(|s| s.instance(id))? else {
            return Ok(Delayed::Gone);
        };
        let sent = std::mem::replace(&mut self.queued.plan_hash, instance.plan.0);
        let installed = self.installation(live)?;
        if !matches!(installed, Delayed::Ready(_)) {
            self.queued.plan_hash = sent;
        }
        Ok(installed)
    }

    /// Whether this build refuses the plan that the answer runs in, or the one
    /// that shows its row that the answer is lost.
    fn waits(&mut self, live: &Live) -> HostResult<bool> {
        let mut installed = self.installation(live)?;
        if matches!(installed, Delayed::Gone) && self.target.owning_row.is_some() {
            let sent = self.queued.plan_hash;
            installed = self.lose(live)?;
            self.queued.plan_hash = sent;
        }
        Ok(matches!(installed, Delayed::Refused))
    }

    /// The plan that this answer runs in. An answer for a row only ends the wait
    /// of that row, so it needs nobody who may write. Without this, a page would
    /// show the request as pending for ever. A handler runs for the person who
    /// made the request. Neither needs the service any more.
    fn installation(&self, live: &Live) -> HostResult<Delayed> {
        let id = commonfabric_core_ir::identity::Id::from_bytes(self.target.instance);
        let actor = self.request.principal;
        let hash = PlanHash(self.queued.plan_hash);
        let installed =
            if !live.core.live_instance(id) {
                Delayed::Gone
            } else if self.target.owning_row.is_some() {
                live.installed_plan(id, hash)?
            } else if live.core.role(actor).is_some_and(|role| {
                role >= self.request.binding.response_role.unwrap_or(Role::Writer)
            }) {
                live.delayed(id, actor, hash)?
            } else {
                Delayed::Gone
            };
        let receives = |installed: &InstancePlan| {
            let mut effects = installed.plan.effects.values();
            effects.any(|effect| effect.receiver.0 == self.target.handler)
        };
        Ok(match installed {
            Delayed::Ready(installed) if !receives(&installed) => Delayed::Gone,
            installed => installed,
        })
    }
}

/// One try to run an event or to take in an answer. A panic closes the space,
/// which finds the same answer first when it reopens. The session of an event
/// sends it again.
struct Attempt {
    directory: std::sync::Arc<crate::directory::create::Shared>,
    /// The request that was answered, or a digest of the event's retry key.
    key: [u8; 32],
}

/// Under which key the server counts the panics of an event.
pub(in crate::directory) fn attempt_key(
    actor: PrincipalId,
    message: &EventMessage,
) -> Option<[u8; 32]> {
    let key = Retry::from_message(actor, message)?;
    let key = [key.principal, key.event, key.target].concat();
    Some(commonfabric_core_ir::bundle::content_hash(&key))
}

/// Whether an event made the server panic so often that it only gets a refusal.
pub(in crate::directory) fn gives_up(panics: u32) -> bool {
    panics > Attempt::LIMIT
}

impl Attempt {
    /// After so many panics an event is refused and its handler does not run
    /// again. If the server panics while it stores the refusal, the refusal is
    /// only sent ([`gives_up`]). An error takes the place of an answer. If the
    /// error makes the server panic too, only that is stored, and neither the
    /// handler nor a rule runs.
    const LIMIT: u32 = 2;

    /// A try to run `message` for `actor`.
    fn event(live: &Live, actor: PrincipalId, message: &EventMessage) -> Option<Self> {
        Some(Self {
            directory: live.application.directory.upgrade()?,
            key: attempt_key(actor, message)?,
        })
    }

    /// How often the server panicked during an earlier try.
    fn panics(&self) -> u32 {
        let interrupted = self.interrupted();
        interrupted.get(&self.key).copied().unwrap_or(0)
    }

    /// Ends the try once its result is stored.
    fn finish(self) {
        self.interrupted().remove(&self.key);
    }

    fn interrupted(&self) -> std::sync::MutexGuard<'_, BTreeMap<[u8; 32], u32>> {
        let interrupted = self.directory.interrupted.lock();
        interrupted.unwrap_or_else(|poison| poison.into_inner())
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if std::thread::panicking() {
            *self.interrupted().entry(self.key).or_default() += 1;
        }
    }
}

/// What work that was admitted earlier finds on its instance.
enum Delayed {
    Ready(Box<InstancePlan>),
    /// This build refuses the plan. The work waits, because a later build can
    /// accept it.
    Refused,
    /// The instance runs another plan, or the actor has lost access to it.
    Gone,
}

impl Delayed {
    fn ready(self) -> Option<InstancePlan> {
        match self {
            Self::Ready(installed) => Some(*installed),
            Self::Refused | Self::Gone => None,
        }
    }
}

impl Live {
    pub(super) fn installation(
        &self,
        id: commonfabric_core_ir::identity::Id,
        actor: PrincipalId,
        hash: PlanHash,
    ) -> HostResult<Option<InstancePlan>> {
        Ok(self.delayed(id, actor, hash)?.ready())
    }

    fn delayed(
        &self,
        id: commonfabric_core_ir::identity::Id,
        actor: PrincipalId,
        hash: PlanHash,
    ) -> HostResult<Delayed> {
        delayed(
            &mut self.reader.borrow_mut(),
            self.core.store(),
            &self.application.plans,
            id,
            actor,
            hash,
            || self.core.plan_lock(hash),
        )
    }

    fn installed_plan(
        &self,
        id: commonfabric_core_ir::identity::Id,
        hash: PlanHash,
    ) -> HostResult<Delayed> {
        installed_plan(
            &mut self.reader.borrow_mut(),
            self.core.store(),
            &self.application.plans,
            id,
            hash,
            || self.core.plan_lock(hash),
        )
    }

    fn reads_instance(
        &self,
        id: commonfabric_core_ir::identity::Id,
        actor: PrincipalId,
    ) -> HostResult<bool> {
        reads_instance(&mut self.reader.borrow_mut(), id, actor)
    }
}

/// A public value can be written to a private field, or carry a label of
/// its own. The caller must be able to read both to learn of the loss.
fn may_report_loss(
    declared: Option<&commonfabric_core_kernel::TimedLabel>,
    value: Option<&Datum>,
    labels: &commonfabric_core_kernel::LabelDictionary,
    clearance: &commonfabric_core_kernel::Clearance,
) -> bool {
    use commonfabric_core_kernel::Atom;
    let (Some(declared), Some(value)) = (declared, value) else {
        return false;
    };
    [declared, &value.label].into_iter().all(|label| {
        labels.resolve(label).is_ok_and(|shape| {
            let mut atoms = shape.confidentiality().iter().flatten();
            shape.exchange_units().is_empty()
                && !atoms.any(|atom| matches!(atom, Atom::Expires(_) | Atom::Ttl(_)))
                && clearance.allows(shape)
        })
    })
}

#[test]
fn a_notice_of_a_dropped_value_checks_the_field_and_the_value() {
    use commonfabric_core_kernel::{Atom, Clearance, Label, LabelDictionary, make_principal};
    let mut labels = LabelDictionary::new();
    let owner = Atom::User(did(&[1; 32]));
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![owner.clone()]],
            ..Default::default()
        })
        .unwrap();
    let public = labels.public();
    let reports =
        |facts: &[Atom], field, label: &commonfabric_core_kernel::TimedLabel, limited: bool| {
            let limit = limited.then(Vec::new);
            let clearance = Clearance::new(
                &make_principal(0, facts),
                &[],
                Default::default(),
                limit.as_ref(),
            );
            let text = Datum::new(Value::Text("typed".into()), label.clone());
            may_report_loss(Some(field), Some(&text), &labels, &clearance)
        };
    let writer = [Atom::User(did(&[2; 32]))];
    assert!(reports(&writer, &public, &public, false));
    assert!(!reports(&writer, &private, &public, false));
    assert!(!reports(&writer, &public, &private, false));
    let owner = [owner];
    assert!(reports(&owner, &private, &public, false));
    assert!(!reports(&owner, &private, &public, true));
}

/// Resolves delayed inputs against the current instance, plan and clearance.
fn delayed(
    reader: &mut binding::Reader,
    store: &Store,
    plans: &SpacePlans,
    id: commonfabric_core_ir::identity::Id,
    actor: PrincipalId,
    hash: PlanHash,
    lock: impl FnOnce() -> binding::Result<Option<Vec<u8>>>,
) -> HostResult<Delayed> {
    match reads_instance(reader, id, actor)? {
        true => installed_plan(reader, store, plans, id, hash, lock),
        false => Ok(Delayed::Gone),
    }
}

/// Whether the label of the instance itself admits `actor`.
fn reads_instance(
    reader: &mut binding::Reader,
    id: commonfabric_core_ir::identity::Id,
    actor: PrincipalId,
) -> HostResult<bool> {
    let Some(class) = reader.read(|s| s.instance_label(id))? else {
        return Ok(true);
    };
    let classes = reader.read(|s| Ok(commonfabric_core_store::labels::LabelStore::load(s)))??;
    let shape = classes.class_shape(class).ok_or("Missing instance label")?;
    Ok(shape.exchange_units().is_empty()
        && crate::describe::clearance(actor, &classes, None).allows(shape))
}

/// The plan of an instance, where it still is the one that `hash` names. `lock`
/// finds the lock of that plan.
fn installed_plan(
    reader: &mut binding::Reader,
    store: &Store,
    plans: &SpacePlans,
    id: commonfabric_core_ir::identity::Id,
    hash: PlanHash,
    lock: impl FnOnce() -> binding::Result<Option<Vec<u8>>>,
) -> HostResult<Delayed> {
    let Some(row) = reader.read(|s| s.instance(id))?.filter(|r| r.plan == hash) else {
        return Ok(Delayed::Gone);
    };
    let bytes = reader
        .read(|s| following::executable_bytes(s, hash))?
        .ok_or("Missing application plan")?;
    let Some(plan) = plans.plan(store, hash, &bytes)? else {
        plans.refusal(hash).ok_or("Invalid application plan")?;
        return Ok(Delayed::Refused);
    };
    if plan.header.lineage != row.lineage {
        return Err("Invalid application plan".into());
    }
    Ok(Delayed::Ready(Box::new(InstancePlan {
        existence: Default::default(),
        plan,
        ui: None,
        hash,
        lock: lock()?,
        branch: None,
    })))
}

impl Live {
    /// A handler may grant and revoke several entries together. Fire only
    /// for the insertions whose original entry is still present.
    pub(in crate::directory) fn inserted_members(
        mut self,
        previous: u64,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let changes = self.core.store().member_changes_after(previous)?;
        for change in changes.iter().filter(|c| c.before.is_none()) {
            if let Some(entry) = self.core.store().members().entry(change.subject)
                && entry.id == change.entry_id
            {
                let id = commonfabric_core_exec::runtime::SpaceMember::from(entry).id;
                self = self.member_inserted(id, settings)?;
            }
        }
        Ok(self)
    }

    /// Run insertion handlers from the durable membership transition. No
    /// subscriber or caller-provided argument participates in the firing.
    pub(in crate::directory) fn member_inserted(
        mut self,
        key: commonfabric_core_ir::identity::Id,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let instances = self.core.rule_instances().collect::<Vec<_>>();
        for instance in instances {
            let id = instance.instance_id;
            let actor = instance.created_by;
            if !self.core.role(actor).is_some_and(Role::can_write) {
                continue;
            }
            let Some(row) = self.reader.borrow_mut().read(|s| s.instance(id))? else {
                continue;
            };
            let Some(installed) = self.installation(id, actor, row.plan)? else {
                continue;
            };
            let plan = &installed.plan;
            for (&rule_id, rule) in &plan.rules {
                if !matches!(rule.trigger, RuleTrigger::Change)
                    || !matches!(rule.mode, RuleMode::EveryOccurrence)
                    || !matches!(rule.principal, RulePrincipal::InstanceOwner)
                    || !matches!(plan.queries[&rule.query].nodes.as_slice(),[node] if plan.member_scan(&node.operator)==Some(&[]))
                {
                    continue;
                }
                let handler = &plan.handlers[&rule.handler];
                let reviewed = settings.requires_review(installed.hash, plan, rule.handler)
                    || plan.interface.trusted_actions.contains_key(&rule.handler);
                if !reviewed && !handler.effects.effects.is_empty() {
                    continue;
                }
                let target = EventTarget {
                    instance: *id.as_bytes(),
                    handler: rule.handler.0,
                    owning_row: None,
                };
                self = self.with_ingress()?;
                let time = self.application.sequencing.event_time(self.core.store())?;
                let Some(Admission::New(entry)) = self.application.reserved()?.admit(
                    actor,
                    target,
                    Some(key.as_bytes().to_vec()),
                    now() as i64,
                    now() as i64,
                )?
                else {
                    continue;
                };
                let mut seed = [0; 32];
                getrandom::fill(&mut seed)?;
                let queued = entry.queue(row.plan.0, vec![], None, time, seed);
                let prepared = if reviewed {
                    Err(call::Reason::evidence())
                } else {
                    self.execution().run(
                        Input::Member(rule_id, key),
                        &installed,
                        target.instance,
                        rule.handler,
                        &queued,
                        &self.application.effects,
                    )
                };
                let mut prepared = prepared.unwrap_or_else(|reason| {
                    // Nobody is shown this refusal, so the log has it. The
                    // log uses the verb number for an exported handler.
                    let name = match handler.exported_verb {
                        Some(verb) => format!("Verb {}", verb.0),
                        None => format!("Handler {}", rule.handler.0),
                    };
                    crate::auth::log_error(
                        &format!(
                            "Rule did not run for a new member in {}",
                            crate::auth::redacted_space(&self.core.space_id())
                        ),
                        format!(
                            "{name} of plan {} was refused as {}",
                            crate::auth::hex(&installed.hash.0),
                            reason.class().name()
                        ),
                    );
                    (
                        EventOverlay::new(EventOutcome::Refused(RefusalReason::Denied(reason))),
                        vec![],
                        Effects::default(),
                    )
                });
                let staged = causes_rules(&prepared.0, &prepared.1, &prepared.2)
                    && self.stage_issues(
                        &queued,
                        (actor, None),
                        target.instance,
                        &installed,
                        &mut prepared.0,
                    )?;
                let mut store = self.core.into_store()?;
                let report = self.application.commit_background(
                    &mut store,
                    self.generation,
                    Some(plan.as_ref()),
                    target,
                    queued,
                    prepared,
                    None,
                    calls::Sender::acting(RuleWriter::new(actor, None), 1),
                    None,
                )?;
                let (store, frames) = Self::install_batch_for(
                    &mut self.engine,
                    &mut self.application,
                    store,
                    &report,
                    None,
                    self.subscribers.keys().copied().collect(),
                    DeliveryOrigin::Other,
                )?;
                self.core = SpaceInstance::open(store, settings.sender_role)?;
                settings.configure(&mut self.core);
                self.position = self
                    .core
                    .store()
                    .reader()?
                    .read(|s| Ok(s.image_positions()?.space_position + 1))?;
                self.release_frames(
                    None,
                    frames,
                    true,
                    None,
                    Publication::Application(target.instance, vec![], DeliveryOrigin::Other, None),
                )?;
                if staged {
                    self = self.drain_issues(None, settings)?.0;
                }
            }
        }
        Ok(self)
    }

    /// Apply admitted responses in this turn, including when another
    /// connector still has an open channel. Responses that are left for a
    /// later turn keep the application pending.
    pub(in crate::directory) fn drive_connectors(
        mut self,
        settings: &CreationPolicy,
        suspended: &mut Option<(OutboxDispatcher, u64)>,
        waker: &std::task::Waker,
        deadline: &mut Option<i64>,
        worker_deadline: &mut Option<i64>,
    ) -> HostResult<Self> {
        use commonfabric_core_store::events::reserved_bound;
        self = self.activate_missing(settings)?;
        let registry = self.application.effects.clone();
        let mut spare = None;
        let space = self.core.space_id();
        let store = self.core.into_store()?;
        let mut dispatcher = if let Some((mut dispatcher, bound)) = suspended.take() {
            spare = Some(dispatcher.resume_writer(store, bound)?);
            dispatcher
        } else {
            OutboxDispatcher::reopen(store, registry.specs().clone())?
        };
        let unsent;
        let time = now() as i64;
        (*deadline, unsent) =
            dispatcher.drive(space, &registry, time, waker, settings.response_share())?;
        self.application.sweep_journal(&dispatcher, settings);
        let requests_changed = std::mem::take(&mut dispatcher.requests_changed);
        let only_sends = self.application.response_turns.only_sends(unsent);
        // Unsent requests need another turn even when this one gives
        // responses a chance. A final attempt can also leave a retry
        // ready with no active channel.
        self.application.pending = !self.application.refresh_demand.is_empty() || unsent;
        if !self.application.pending {
            let waiting = dispatcher.waiting_for_workers(&registry, time, worker_deadline)?;
            if let Some(channel) = deadline {
                // A model may still be streaming when a worker loses its lease.
                if let Some(worker) = *worker_deadline {
                    *channel = (*channel).min(worker);
                }
            } else {
                self.application.pending = !waiting;
            }
        }
        let store = if deadline.is_some() {
            // The dispatcher's channels and cancellation tokens stay
            // alive while its writer is checked out by the directory.
            let bound = reserved_bound(dispatcher.outbox().store())?;
            let mut store = match spare.take() {
                Some(s) => s,
                None => Store::open_in_memory()?,
            };
            std::mem::swap(dispatcher.store_mut(), &mut store);
            *suspended = Some((dispatcher, bound));
            store
        } else {
            dispatcher.into_store()
        };
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);

        if requests_changed {
            self.requests_changed()?;
        }
        let (mut replies, mut more) = match only_sends {
            true => (vec![], true),
            false => Response::pending(&self)?,
        };
        // Publish one response at a time when a downstream writer rule
        // depends on this space. Pending responses remain in ingress order.
        if replies.len() > 1 && self.has_rules_downstream()? {
            replies.truncate(1);
            more = true;
        }
        self.application.pending |= more;
        if replies.len() < 2 {
            return self.apply_responses(settings, &registry, replies);
        }
        let apply = |live: Self| {
            let live = live.apply_responses(settings, &registry, replies)?;
            Ok((live, ()))
        };
        Ok(self.publish_together(settings, apply)?.0)
    }

    /// Brings the attached queue and directory image to the same durable cut.
    pub(in crate::directory) fn sync_external(
        mut self,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        if let Some(mut report) =
            self.with_space_engine(|engine| engine.external_report(self.core.store()))?
        {
            // External log records contain prior images. Resolve the lifetime
            // of changed owners only when a connection retains session fields.
            if !report.changed.is_empty()
                && let Some(directory) = self.application.directory.upgrade()
                && directory.columns.tracks(self.core.space_id())
            {
                self.core.store().read(|snapshot| {
                    for &(relation, id) in &report.changed {
                        if snapshot.get(relation, &id)?.is_none() {
                            report.removed.insert(id);
                        }
                    }
                    Ok(())
                })?;
            }
            let store = Self::install_batch(
                &mut self.engine,
                &mut self.application,
                self.core.into_store()?,
                &report,
            )?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        Ok(self)
    }

    /// Advances the image past administrative commits, which take a batch
    /// outside the row queue. A cached plan set, link destination or append
    /// position holds across a row batch alone, so an installed batch clears
    /// all three.
    pub(in crate::directory) fn advance_image(
        mut self,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let before = self.application.changed.as_ref().map(|c| c.0);
        self = self.sync_external(settings)?;
        if self.application.changed.as_ref().map(|c| c.0) != before {
            self.application.clear_page();
            self.application.sequencing.positions.clear();
        }
        Ok(self)
    }

    fn apply_responses(
        mut self,
        settings: &CreationPolicy,
        registry: &Registry,
        replies: Vec<Response>,
    ) -> HostResult<Self> {
        self = self.sync_external(settings)?;
        self.application.response_writer = None;
        let directory = self.application.directory.upgrade();
        let directory = directory.ok_or("Directory stopped")?;
        let start = std::time::Instant::now();
        for (index, mut reply) in replies.into_iter().enumerate() {
            if index > 0 && start.elapsed() >= settings.response_share() {
                self.application.pending = true;
                break;
            }
            let attempt = Attempt {
                directory: directory.clone(),
                key: reply.request.request_id,
            };
            let given_up = attempt.panics() >= Attempt::LIMIT;
            let spent = attempt.panics() > Attempt::LIMIT;
            #[cfg(test)]
            if !given_up && let Some(hook) = &settings.before_answer {
                hook(attempt.key);
            }
            // A fetched value is read by the clock that decides its freshness.
            reply.queued.admitted_at_ms = (now() / 1000 * 1000) as i64;
            // The answer starts what is due as a change of one person does: the
            // first who may write of those who waited for it.
            let person = self.answered(&reply.causes)?;
            let nobody = person.is_none() && !reply.causes.is_empty();
            let (person, peer) = person.unwrap_or((reply.request.principal, None));
            let person = (person, peer.as_deref());
            self.application.response_writer = Some(match nobody {
                true => RuleWriter::ended(person.0),
                false => RuleWriter::new(person.0, person.1),
            });
            let mut installed = reply.installation(&self)?.ready();
            let lost = installed.is_none() && reply.target.owning_row.is_some();
            if lost {
                installed = reply.lose(&self)?.ready();
            }
            let answered = matches!(reply.result.response, OutboxResponse::Ok(_));
            if given_up {
                note(
                    "Gave up an answer to a stored request, because the server failed twice \
                     while it took it in"
                        .into(),
                );
                if answered {
                    reply.result.response = OutboxResponse::Unknown;
                    reply.queued.arguments = vec![reply.result.argument()?];
                }
            }
            let instead = if given_up {
                Some(LostAnswer::Unknown)
            } else {
                lost.then_some(LostAnswer::Expired)
            };
            if let Some(row) = reply.target.owning_row
                && let Some(installed) = &installed
                && let Some(site) = super::demand::answered_by(
                    installed,
                    reply.target.instance,
                    reply.target.handler,
                )
                && self
                    .reader
                    .borrow_mut()
                    .read(|s| s.get(site.relation, &row))?
                    .is_some_and(|r| r.owner == reply.target.instance)
            {
                self = self.with_ingress()?;
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                let staged = !spent
                    && self.stage_issues(
                        &reply.queued,
                        person,
                        reply.target.instance,
                        installed,
                        &mut overlay,
                    )?;
                let scans = std::mem::take(&mut self.application.sequencing.scan_limits);
                let store = self.core.into_store()?;
                restore::record_scan_limits(store.path(), &scans)?;
                let mut outbox = super::demand::outbox(store)?;
                let report =
                    site.receive(&mut outbox, reply.queued, &overlay.rule_firings, instead)?;
                attempt.finish();
                let store = Self::install_batch(
                    &mut self.engine,
                    &mut self.application,
                    outbox.into_store(),
                    &report,
                )?;
                self.core = SpaceInstance::open(store, settings.sender_role)?;
                settings.configure(&mut self.core);
                if !reply.causes.is_empty() {
                    let waited = (reply.target.owning_row, &*reply.acts);
                    restore::forget_causes(self.core.store(), waited, reply.request.batch)?;
                }
                if !report.changed.is_empty() {
                    self.publish_response(reply.target.instance)?;
                    if staged {
                        self = self.drain_issues(person.1, settings)?.0;
                    }
                }
                continue;
            }
            reply.queued.admitted_at_ms =
                self.application.sequencing.event_time(self.core.store())?;
            let mut prepared = match &installed {
                Some(installed) if reply.target.owning_row.is_some() => {
                    match reply.finish_agent(&self, installed, lost) {
                        Ok(prepared) => Ok(prepared),
                        Err(Unprepared::Refused(reason)) => Err(reason),
                        Err(Unprepared::Answer(disposition)) => Ok(self
                            .execution()
                            .declined(Input::Response(&reply.result), disposition)),
                    }
                }
                Some(_) if spent => Err(call::Reason::handler()),
                Some(installed) => {
                    let mut execution = self.execution();
                    execution.began = Some(person.0);
                    execution.unattended = nobody;
                    execution.run(
                        Input::Response(&reply.result),
                        installed,
                        reply.target.instance,
                        HandlerId(reply.target.handler),
                        &reply.queued,
                        registry,
                    )
                }
                None => Err(call::Reason::not_found()),
            }
            .unwrap_or_else(|reason| {
                (
                    EventOverlay::new(EventOutcome::Refused(RefusalReason::Denied(reason))),
                    vec![],
                    Effects::default(),
                )
            });
            self = self.with_ingress()?;
            let mut staged = false;
            if !spent && let Some(plan) = &installed {
                staged = self.stage_issues(
                    &reply.queued,
                    person,
                    reply.target.instance,
                    plan,
                    &mut prepared.0,
                )?;
            }
            if staged && reply.target.owning_row.is_some() {
                let writer = self
                    .application
                    .response_writer
                    .as_ref()
                    .ok_or("Missing agent writer")?;
                prepared
                    .2
                    .continuations
                    .push(reply.continuation(writer, &prepared.0)?);
            }
            let others = prepared.2.others().map(|(id, _)| *id).collect::<Vec<_>>();
            for (target, plan) in prepared.2.others() {
                if *target != reply.target.instance {
                    let overlay = &mut prepared.0;
                    staged |= self.stage_issues(&reply.queued, person, *target, plan, overlay)?;
                }
            }
            let mut store = self.core.into_store()?;
            if !prepared.1.is_empty()
                && let Some(writer) = &self.application.response_writer
            {
                writer.awaits(&store, &reply.queued)?;
            }
            let writer = self
                .application
                .response_writer
                .clone()
                .ok_or("Missing response writer")?;
            let report = self.application.commit_background(
                &mut store,
                self.generation,
                installed.as_ref().map(|p| &**p.plan),
                reply.target,
                reply.queued,
                prepared,
                None,
                calls::Sender::acting(writer, 0),
                person.1,
            )?;
            attempt.finish();
            self.application.pending |= !report.outbox.is_empty();
            let store =
                Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
            if !reply.causes.is_empty() {
                let waited = (reply.target.owning_row, &*reply.acts);
                restore::forget_causes(self.core.store(), waited, reply.request.batch)?;
            }
            if staged {
                self = self.drain_issues(person.1, settings)?.0;
            }
            if !report.changed.is_empty() {
                self.publish_response(reply.target.instance)?;
                for other in others {
                    self.publish_response(other)?;
                }
            }
        }
        Ok(self)
    }
}

impl Live {
    /// For whom an answer starts what is due (VIEW-90): the first of `causes` who
    /// may write, or else the first whose limits are known.
    pub(in crate::directory) fn answered(
        &self,
        causes: &[PrincipalId],
    ) -> HostResult<Option<(PrincipalId, Option<Arc<Peer>>)>> {
        let mut people = vec![];
        for &began in causes {
            people.extend(self.continues(began)?);
        }
        let writes = |(person, peer): &&(PrincipalId, Option<Arc<Peer>>)| {
            let role = match peer {
                Some(peer) => peer.access(self),
                None => self.core.role(*person),
            };
            role.is_some_and(Role::can_write)
        };
        let first = people.iter().find(writes).or(people.first());
        // The same person can also wait for it in a session without limits.
        let own = first.and_then(|(person, _)| {
            let mut own = people.iter().filter(writes);
            own.find(|(other, peer)| other == person && peer.is_none())
        });
        Ok(own.or(first).cloned())
    }
}

// A signed review passed the socket's render check before admission.
// Its delivery can expire while queued or while preparing the write.
fn review_failure(peer: &Peer, message: &EventMessage) -> ReasonClass {
    let deadline = crate::directory::gesture::deadline(peer, message);
    writer_refusal(true, deadline, now()).unwrap_or(ReasonClass::Evidence)
}

/// Why a handler was refused. `over_day` is the daily number of the space, if the
/// handler asked for more paid requests than that (EFFECT-87).
fn budget_reason(reason: call::Reason, over_day: Option<u32>) -> call::Reason {
    match over_day.filter(|_| reason.class() == ReasonClass::Budget) {
        Some(limit) => call::Reason::limited(call::Limit::DailyCalls, limit.into()),
        None => reason,
    }
}

fn invocation(
    generation: u64,
    m: &EventMessage,
    disposition: Disposition,
    applied: bool,
) -> EventOutcome {
    calls::receipt(generation, &m.client_event_id, disposition, applied)
}

fn writer_refusal(authorized: bool, deadline: Option<u64>, at: u64) -> Option<ReasonClass> {
    if !authorized {
        return Some(ReasonClass::ENDED);
    }
    deadline
        .is_some_and(|end| at > end)
        .then_some(ReasonClass::StaleRender)
}

#[test]
fn review_expiring_in_the_writer_queue_requests_a_fresh_render() {
    let rendered = 125;
    let validity = 60_000;
    let deadline = Some(rendered + validity);
    assert_eq!(writer_refusal(true, deadline, rendered + validity), None);
    assert_eq!(
        writer_refusal(true, deadline, rendered + validity + 1),
        Some(ReasonClass::StaleRender)
    );
    assert_eq!(writer_refusal(true, None, rendered + validity + 1), None);
    assert_eq!(
        writer_refusal(false, deadline, rendered),
        Some(ReasonClass::ENDED)
    );
}

/// CLIENT-68. The view that a press names was the latest one when the press was
/// admitted. The next one can be sent while the write is prepared.
#[test]
fn a_delivery_that_is_replaced_before_the_commit_bounds_the_press() -> HostResult<()> {
    use crate::directory::routing::tests::{attach_signature, connect};
    use crate::lifecycle::{Deployment, interaction::Evidence};
    use crate::protocol::{
        ClientMessage, FirstMessage, Positions, ServerMessage, SubscribeMessage, ViewWindow,
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_kernel::trusted::interaction::Review;
    use commonfabric_core_protocol::interaction::{
        Action, Authority, Body, Event, Invocation, Signed, Target,
    };
    const VALIDITY: u64 = 60_000;
    let instance = [3; 32];
    let plan_hash = [4; 32];
    let send = |peer: &Peer, seq, at| {
        let view = ServerMessage::First(FirstMessage {
            seq,
            sub_id: 1,
            request_id: 1,
            positions: Positions {
                space: 7,
                user: None,
            },
            dictionaries: Default::default(),
            rows: vec![],
            support_rows: vec![],
            changes: None,
        });
        let mut renders = peer.verified.renders.lock().unwrap();
        renders.delivered(&view.encode().unwrap(), seq, at, VALIDITY);
    };
    let evidence = Signed {
        request_id: 1,
        session_slot: 0,
        space: vec![0; 1952],
        body: Body::Invoke(Invocation {
            branch: None,
            client_event_id: vec![1; 32],
            event_seq: 1,
            created_at_ms: now(),
            action: Action::Event(Box::new(Event {
                statement: vec![],
                target: Target {
                    instance,
                    handler: 1,
                    owning_row: None,
                },
                plan_hash,
                after_burst_id: None,
                sealed_burst: None,
                arguments: vec![],
                dependencies: vec![],
                session_scope_values: vec![],
                authority: Authority::Reviewed(Box::new(Review {
                    template_hash: [0; 32],
                    action_node: 0,
                    path: [1u32.to_le_bytes(), 4u32.to_le_bytes()].concat(),
                    instance_handle: instance.to_vec(),
                    row_handle: instance.to_vec(),
                    rendered_positions: 7u64.to_le_bytes().to_vec(),
                    render_seq: 5,
                    snapshot_digest: [0; 32],
                    discloses_digest: [0; 32],
                    inputs_digest: [0; 32],
                    acts: vec![],
                })),
            })),
        }),
        signature: vec![0; commonfabric_core_identity::SIGNATURE_LEN],
    };
    let message = EventMessage {
        statement: vec![],
        client_event_id: vec![1; 32],
        space: vec![2; 32],
        instance: instance.to_vec(),
        plan: Some(plan_hash),
        handler: 1,
        created_at_ms: now() as f64,
        owning_row: None,
        arguments: vec![],
        session_values: vec![],
        dependencies: vec![],
        evidence: Some(evidence.encode().unwrap()),
    };
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    // How long before the commit the next view was sent.
    for (replaced, commits) in [(None, true), (Some(0), true), (Some(2 * VALIDITY), false)] {
        let (_lease, mut peer, _output) = connect(&host);
        std::sync::Arc::get_mut(&mut peer)
            .unwrap()
            .verified
            .validity = VALIDITY;
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: message.space.clone(),
            instance: message.instance.clone(),
            view: 4,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 64,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        peer.verified
            .renders
            .lock()
            .unwrap()
            .request(&subscribe, true);
        send(&peer, 5, now() - 3 * VALIDITY);
        attach_signature(&peer, &message);
        let admitted = crate::directory::gesture::rendered(&peer, &message);
        if let Some(Evidence::Event(_, proof)) = &mut *peer.verified.invocation.lock().unwrap() {
            proof.render_deadline = admitted.map(|(_, render)| render.until);
        }
        assert_eq!(peer.verified.render_deadline(&message), Some(u64::MAX));
        if let Some(ago) = replaced {
            send(&peer, 6, now() - ago);
        }

        // The end that the delivery had at the admission refuses none of them.
        let admitted = peer.verified.render_deadline(&message);
        assert_eq!(writer_refusal(true, admitted, now()), None);

        let report = commit(
            &mut Store::open_in_memory()?,
            &mut Default::default(),
            &Registry::default(),
            None,
            QueuedEvent {
                provenance: None,
                ingress: 1,
                principal: peer.session.principal.0,
                target: vec![1],
                retry_key: None,
                plan_hash,
                arguments: vec![],
                evidence: None,
                admitted_at_ms: now() as i64,
                random_seed: [0; 32],
            },
            (
                EventOverlay::new(EventOutcome::Accepted(vec![])),
                vec![],
                Effects::default(),
            ),
            Some(Caller {
                peer: &peer,
                message: Some(&message),
                generation: 1,
                signed: None,
                replay: None,
            }),
        )?;
        let stale = Disposition::Refused {
            reason: call::Reason::stale_render(),
        };
        let expected = if commits {
            EventOutcome::Accepted(vec![])
        } else {
            invocation(1, &message, stale, false)
        };
        assert_eq!(report.outcomes[0].1, expected, "{replaced:?}");
    }
    Ok(())
}

/// The sequencer charges the detached signature and interns the key separately.
fn submission_len(queued: usize, signed: Option<&SignedBy>) -> usize {
    queued.saturating_add(signed.map_or(0, |_| {
        commonfabric_core_store::log::LoggedSignature::CARRIED_BYTES
    }))
}

/// The live caller authorizes the commit. On merge, the original branch
/// writer supplies the signature and delegation chain.
#[derive(Clone, Copy)]
struct Caller<'a> {
    peer: &'a Peer,
    message: Option<&'a EventMessage>,
    generation: u64,
    signed: Option<&'a SignedBy>,
    replay: Option<&'a BranchEvent>,
}

impl Caller<'_> {
    /// Whose act waits for the answer to a request of this event. A merge makes
    /// the requests of a branch's events within the limits of the session that
    /// merges. It cannot use the authority of a delegate who wrote an event, and
    /// lends its own to nobody else.
    fn writer(&self) -> RuleWriter {
        let person = self.peer.session.principal;
        let own = RuleWriter::new(person, Some(self.peer));
        let Some(event) = self.replay else {
            return own;
        };
        let author = PrincipalId(event.principal);
        match author == person {
            _ if event.provenance.is_some() => RuleWriter::ended(author),
            true => own,
            false if own.limits.is_some() => RuleWriter::ended(author),
            false => RuleWriter::new(author, None),
        }
    }
}

#[test]
fn refused_export_upload_leaves_no_classes() -> HostResult<()> {
    use crate::exec_core::fixture::{REL, fixture};
    use commonfabric_core_store::schema::{BlobRef, Upload};
    let mut store = Store::open_in_memory()?;
    let plan = fixture();
    store.install_plan(&plan)?;
    let mut classes = LabelStore::open(&store)?;
    classes.write(&mut store, |_| Ok(()))?;
    let before = classes.next_class(0)?;
    let blob = BlobRef {
        space: [1; 32],
        hash: [2; 32],
        size: 5,
        media_type: "image/png".into(),
        upload: Some(Box::new(Upload {
            id: [3; 32],
            received_at: 7,
            from_address: false,
        })),
    };
    let shape =
        commonfabric_core_kernel::FactoredLabel::try_from(commonfabric_core_kernel::Label {
            integrity: vec![commonfabric_core_exec::runtime::file_evidence(&blob).unwrap()],
            ..Default::default()
        })?;
    let queued = QueuedEvent {
        ingress: 1,
        principal: [1; 32],
        target: vec![1],
        retry_key: None,
        plan_hash: [4; 32],
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 7,
        random_seed: [0; 32],
        provenance: None,
    };
    let mut effects = Effects::default();
    effects.staged_labels.push(shape);
    // The prepared upload passes execution but its row observation is
    // stale when the sequencer evaluates the guard.
    let mut upload = EventOverlay::new(EventOutcome::Accepted(vec![]));
    upload.version_guards.push((
        RelationKey {
            lineage: plan.header.lineage,
            relation: REL,
        },
        [8; 32],
        Some(1),
    ));
    let report = commit(
        &mut store,
        &mut Default::default(),
        &Registry::default(),
        None,
        queued,
        (upload, vec![], effects),
        None,
    )?;
    assert_eq!(report.refused, 1);
    assert_eq!(LabelStore::open(&store)?.next_class(0)?, before);
    Ok(())
}

pub(super) fn record_classes(
    store: &mut Store,
    shapes: &[commonfabric_core_kernel::FactoredLabel],
) -> binding::Result<()> {
    if !shapes.is_empty() {
        let invalid = |_| binding::Error::Format("Cannot record label class");
        let mut classes = LabelStore::open(store).map_err(invalid)?;
        let first = classes.next_class(0).map_err(invalid)?;
        classes
            .write(store, |tx| {
                for (i, shape) in shapes.iter().enumerate() {
                    if tx.intern_class_shape(shape)? != first + i as u32 {
                        return Err(commonfabric_core_store::labels::Error::Write(
                            "Label class number changed",
                        ));
                    }
                }
                Ok(())
            })
            .map_err(invalid)?;
    }
    Ok(())
}

/// The home stopped answering during a rule evaluation. The sequencer must
/// leave no outcome that a retry would take for a refusal.
#[derive(Debug)]
struct WaitingForHome;

impl std::fmt::Display for WaitingForHome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The home cannot confirm the delegation")
    }
}

impl std::error::Error for WaitingForHome {}

/// Admission and evaluation run under the directory lock. The authority
/// registry can also change independently between evaluation and commit.
fn commit(
    store: &mut Store,
    sequencing: &mut super::Sequencing,
    registry: &Registry,
    plan: Option<&ExecutablePlan>,
    queued: QueuedEvent,
    (overlay, requests, effects): Prepared,
    caller: Option<Caller<'_>>,
) -> binding::Result<BatchReport> {
    commit_batch(
        None,
        None,
        store,
        sequencing,
        registry,
        plan,
        queued,
        (overlay, requests, effects),
        caller,
    )
    .map(|(report, _)| report)
}

#[allow(clippy::too_many_arguments)]
fn commit_batch(
    engine: Option<&mut ExecSpaceCore>,
    paired: Option<(QueuedEvent, EventOverlay)>,
    store: &mut Store,
    sequencing: &mut super::Sequencing,
    registry: &Registry,
    plan: Option<&ExecutablePlan>,
    queued: QueuedEvent,
    (overlay, requests, effects): Prepared,
    caller: Option<Caller<'_>>,
) -> binding::Result<(BatchReport, Option<calls::Sent>)> {
    if let Some(caller) = &caller
        && !requests.is_empty()
    {
        let recorded = caller.writer().awaits(store, &queued);
        recorded.map_err(|_| binding::Error::Format("Cannot record who waits for an answer"))?;
    }
    let limits = BatchLimits::default();
    let time = queued.admitted_at_ms;
    let mut overlay = overlay;
    let mut effects = effects;
    if !effects.staged_labels.is_empty() {
        let invalid = |_| binding::Error::Format("Cannot stage event labels");
        let classes = LabelStore::open(store).map_err(invalid)?;
        for (index, shape) in effects.staged_labels.iter().enumerate() {
            overlay
                .classes
                .push((classes.next_class(index).map_err(invalid)?, shape.clone()));
        }
    }
    let actor = PrincipalId(queued.principal);
    let mut fits = true;
    for child in &effects.children {
        fits &= child.fits(store, &mut sequencing.misfits)?;
    }
    // The sequencer checks the rows of the overlay. These values reach the
    // store beside it.
    if store.holds_foreign_file(effects.owned_values())? {
        overlay
            .commit_decision
            .refuse(RefusalReason::from(ReasonClass::Unsupported(
                Unsupported::File,
            )));
    } else if !fits {
        overlay
            .commit_decision
            .refuse(RefusalReason::from(ReasonClass::Unsupported(
                Unsupported::Tables,
            )));
    } else if !effects.children.is_empty() {
        // A creation registers the classes of the new instance's policies.
        // Record the event's own classes first, so that they keep the numbers
        // that its rows hold. A claim needs the registry as it is afterward.
        record_classes(store, &effects.staged_labels)?;
        for child in &mut effects.children {
            match child.prepare(store, actor)? {
                Ok(rows) => overlay.upserts.extend(
                    rows.into_iter()
                        .filter(|(key, row)| !effects.changed_seeds.contains(&(*key, row.id))),
                ),
                Err(class) => {
                    overlay.commit_decision.refuse(RefusalReason::from(class));
                    break;
                }
            }
        }
    }
    let claims = match overlay.plane_records.as_slice() {
        [PlaneRecord::Membership { .. }] => None,
        [] => None,
        [
            PlaneRecord::Membership { .. },
            PlaneRecord::ConsumedClaim { claim },
        ]
        | [PlaneRecord::ConsumedClaim { claim }] => Some((
            *claim,
            LabelStore::open(store).map_err(|_| binding::Error::Format("Cannot load claims"))?,
        )),
        _ => return Err(binding::Error::Format("Invalid application claims")),
    };
    let (proof, creator_delegate) = match caller {
        Some(Caller {
            replay: Some(event),
            ..
        }) => (
            event.provenance.clone(),
            event.provenance.as_ref().map(|p| p.delegate),
        ),
        Some(Caller { peer, .. }) => (peer.provenance(), peer.creator_delegate()),
        None => (effects.writer.clone(), effects.creator_delegate),
    };
    // A lineage keeps the text indexes of one plan. The owner of a lent list searches
    // the rows that the event writes there.
    // For other lists, the plan of the event's own instance comes first, so that the
    // events of a page do not replace the indexes in turn.
    let owners = effects.list_owners.values();
    let others = effects.others().map(|(_, p)| (&**p.plan, p.hash));
    let created = effects.created().map(|(_, plan)| plan);
    let writers = owners
        .map(|(plan, hash)| (&***plan, *hash))
        .chain(plan.map(|plan| (plan, PlanHash(queued.plan_hash))))
        .chain(others)
        .chain(created);
    let mut text = ExecSpaceCore::directory_text(
        store,
        &writers.collect::<Vec<_>>(),
        &mut sequencing.checked,
        &overlay,
    )?;
    if let Some((event, edit)) = &paired {
        text.include_setter(
            store,
            plan,
            PlanHash(event.plan_hash),
            &mut sequencing.checked,
            edit,
        )?;
    }
    let scans = std::mem::take(&mut sequencing.scan_limits);
    // The writer claims an epoch when it first commits to the space and
    // again once another sequencer has written to it. In between it resumes
    // the claim, which every transaction still verifies (STORE-27).
    let state = sequencing.claim(store, limits)?;
    let mut sequencer = Sequencer::resume(store, state);
    let time = time.max(sequencer.coarse_time_ms());
    let mut written = super::Written::default();
    if let Some((_, edit)) = &paired {
        written.add(edit);
    }
    written.add(&overlay);
    written.left.extend(&effects.left);
    let mut prepared = Some((overlay, requests));
    let check = OutboxCheck {
        sinks: registry.specs(),
    };
    // A new device grant can start within this coarse execution tick.
    // Check its actual validity at commit, including any durable clock floor.
    let ingress = queued.ingress;
    let signed = match &effects.settles {
        Some(settled) => settled.signed.as_ref(),
        None => caller.and_then(|caller| caller.signed),
    };
    let mut prepare = text.prepare();
    let mut events = vec![];
    let paired_ingress = paired.as_ref().map(|(e, _)| e.ingress);
    let mut first = paired.map(|(event, overlay)| {
        events.push(event);
        overlay
    });
    events.push(queued);
    let mut signatures = BTreeMap::new();
    let mut signer_keys = BTreeMap::new();
    if let Some(proof) = signed {
        for event in &events {
            signatures.insert(event.ingress, proof.signature.clone());
            signer_keys.insert(event.ingress, Box::new(proof.key));
        }
    }
    let mut pair_expired = false;
    let mut sent = None;
    let report = check.submit_using(
        &mut sequencer,
        events,
        BatchOptions {
            signatures,
            signer_keys,
            call: if effects.received {
                Some(CallCommit::Receiving {
                    through_ms: time
                        .saturating_add_unsigned(commonfabric_core_store::calls::RECEIPT_MS),
                })
            } else if effects.settles.is_some() {
                Some(CallCommit::Settling)
            } else {
                effects
                    .dispatch
                    .as_ref()
                    .is_some_and(|dispatch| dispatch.waits)
                    .then_some(CallCommit::Sending { ingress })
            },
            remote_basis: effects.basis.clone(),
            derive: Some(&mut prepare),
            write_plane: Some(Box::new(|writer, records| {
                let records = match records {
                    [PlaneRecord::Membership { .. }, rest @ ..] => rest,
                    _ => records,
                };
                if !records.is_empty() {
                    let Some((id, labels)) = &claims else {
                        return Err(binding::Error::Format("Unexpected claim"));
                    };
                    if records != [PlaneRecord::ConsumedClaim { claim: *id }] {
                        return Err(binding::Error::Format("Mismatched claim"));
                    }
                    if let Some(first) = paired_ingress {
                        writer.record_reviewed_origin(first)?;
                    }
                    writer.record_reviewed_origin(ingress)?;
                    labels
                        .consume_in_batch(writer, ConsumedClaim { class: 0, id: *id })
                        .map_err(|_| binding::Error::Format("Cannot consume review nonce"))?;
                }
                if let Some(proof) = proof {
                    if let Some(first) = paired_ingress {
                        writer.record_provenance(first, &proof)?;
                    }
                    writer.record_provenance(ingress, &proof)?;
                }
                for (scan, limits) in &scans {
                    writer.record_scan_limits(*scan, &limits.name, &limits.bytes)?;
                }
                sent = effects.commit(writer, ingress, actor, creator_delegate)?;
                if let Some(settled) = &effects.settles {
                    commonfabric_core_store::calls::answer(
                        writer,
                        settled.first,
                        settled.sequence,
                        &settled.answer,
                        time,
                    )?;
                    commonfabric_core_store::calls::remove(
                        writer,
                        settled.sequence,
                        settled.unknown,
                    )?;
                }
                Ok(())
            })),
            coarse_time_ms: time,
            ..Default::default()
        },
        |_, view| {
            let at = now().max(time as u64);
            let active = |peer: &Peer| -> binding::Result<bool> {
                let live = peer.verified.live_at_commit(at).ok_or_else(|| {
                    binding::Error::Io(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        WaitingForHome,
                    ))
                })?;
                Ok(live && peer.active())
            };
            if let Some(mut edit) = first.take() {
                pair_expired = match caller {
                    Some(caller) => !active(caller.peer)?,
                    None => true,
                };
                if pair_expired {
                    edit.commit_decision
                        .refuse(RefusalReason::from(ReasonClass::ENDED));
                    return Ok((EventOverlay::new(edit.commit_decision), vec![]));
                }
                return Ok((edit, vec![]));
            }
            if let Some(Caller {
                peer,
                message,
                generation,
                ..
            }) = caller
                && let Some(reason) = writer_refusal(
                    !pair_expired && active(peer)?,
                    message.and_then(|m| crate::directory::gesture::deadline(peer, m)),
                    at,
                )
            {
                let Some(message) = message else {
                    return Ok((
                        EventOverlay::new(EventOutcome::Refused(RefusalReason::from(reason))),
                        vec![],
                    ));
                };
                return Ok((
                    EventOverlay::new(invocation(
                        generation,
                        message,
                        RefusalReason::from(reason).disposition(),
                        false,
                    )),
                    vec![],
                ));
            }
            let (mut overlay, requests) = prepared.take().expect("single event");
            if let Some((entry, field, class)) = &effects.editor {
                commonfabric_core_exec::runtime::collaborative::durable::stage(
                    view,
                    &mut overlay,
                    entry,
                    |_| Ok(*field),
                    |_| Ok(*class),
                )?;
            }
            // Handler assignments and typing advance the same history.
            // Keep the mapper's working rows out of the page's catalog.
            let mut parts = effects
                .part_text
                .iter()
                .map(|part| (part, part.row.clone()))
                .collect::<Vec<_>>();
            for write in &effects.edits {
                use commonfabric_core_exec::runtime::collaborative::durable::Write;
                let start = overlay.upserts.len();
                let target = match write {
                    Write::Position(field, _, anchor) => {
                        if let Some((_, row)) = parts.iter().find(|(p, _)| p.field == anchor.holder)
                        {
                            overlay.upserts.push((anchor.holder.relation, row.clone()));
                        }
                        Some(field)
                    }
                    Write::Edit(field, ..) => Some(field),
                    Write::Clear(_) => None,
                };
                let target = target
                    .and_then(|field| parts.iter_mut().find(|(part, _)| part.field == *field));
                if let Some((part, row)) = target {
                    overlay.upserts.push((part.field.relation, row.clone()));
                    write.stage_in(view, &mut overlay, Some(&part.plan))?;
                    if matches!(write, Write::Edit(..)) {
                        *row = overlay
                            .upserts
                            .pop()
                            .ok_or(binding::Error::Format("Missing part text"))?
                            .1;
                    }
                    overlay.upserts.truncate(start);
                } else {
                    write.stage(view, &mut overlay)?;
                    if matches!(write, Write::Position(..)) {
                        overlay.upserts.truncate(start);
                    }
                }
            }
            Ok((overlay, requests))
        },
        |seq, events, handler, options| match engine {
            Some(engine) => engine.submit_verbs(seq, events, handler, options),
            None => seq.submit(events, handler, options),
        },
    );
    if let (Ok(batch), Some((id, _)), Some(Caller { peer, .. })) = (&report, claims, caller)
        && batch.outcomes.last().is_some_and(|(_, o)| o.applied())
        && let Ok(mut reviews) = peer.reviews.lock()
    {
        reviews.remove(&crate::auth::hex(&id));
    }
    if let Ok(batch) = &report
        && !batch.outbox.is_empty()
    {
        let now = time as u64;
        for (&(what, payer), &requests) in &effects.asked {
            let end = match what {
                Counted::Day { .. } => Rates::day_end(now),
                Counted::Service(_) | Counted::Call(..) => Rates::service_end(now),
            };
            registry
                .rates()
                .add_stored(store, (what, payer), (now, end), requests);
        }
    }
    sequencing.finish_positions(&report, &written, &effects.positions);
    // Only the WAL guard confirms rollback. Retire the projections so a
    // retried event can commit before the next demand rebuilds them.
    if matches!(report, Err(binding::Error::WalBudgetExceeded)) {
        store.write(|w| w.retire_text_sites(0))?;
    }
    // The WAL guard can roll back the writer hook and commit a refusal.
    // Only the final outcome can publish the hook's sequence and routes.
    let report = report?;
    let sent = sent.filter(|_| {
        report
            .outcomes
            .last()
            .is_some_and(|(id, outcome)| *id == ingress && outcome.applied())
    });
    Ok((report, sent))
}

/// Why a branch did not take an event. Nothing of the event remains, and the
/// space goes on. Returns nothing for a fault of the store.
fn unrecorded(error: &AdminError) -> Option<call::Reason> {
    let exceeded = |error: &binding::Error| {
        matches!(error, binding::Error::WalBudgetExceeded).then(call::Reason::budget)
    };
    let history = match error {
        AdminError::Refused(class) => return call::Reason::from_class(*class),
        AdminError::Denied(reason) => return Some(reason.clone()),
        AdminError::Save(refusal) => return call::Reason::from_class(refusal.class()),
        AdminError::Store(error) => return exceeded(error),
        AdminError::History(error) => error,
    };
    match history {
        HistoryError::PolicyUnavailable(_) | HistoryError::UnsupportedOverlay => {
            Some(call::Reason::unsupported(Unsupported::Branch))
        }
        HistoryError::Label(_, reason) => Some(reason.as_ref().clone()),
        HistoryError::PolicyLoosening(_) | HistoryError::WriteDenied(_) => {
            Some(call::Reason::unsupported(Unsupported::Branch))
        }
        HistoryError::Unauthorized(_) => Some(call::Reason::role(Role::Writer)),
        HistoryError::Floors(_) => Some(call::Reason::evidence()),
        // The table lacks the field (STORE-23), or the server does not know
        // the declarations of a row (LIFE-100).
        HistoryError::Undeclared(_)
        | HistoryError::Undecoded(_)
        | HistoryError::AmbiguousPlan(_) => Some(call::Reason::unavailable()),
        HistoryError::StaleBranch => Some(call::Reason::not_found()),
        HistoryError::Store(error) => exceeded(error),
        HistoryError::InvalidBranch
        | HistoryError::Labels(_)
        | HistoryError::OutsideHistory { .. }
        | HistoryError::NoEventAtGenesis
        | HistoryError::LayoutChanged(_)
        | HistoryError::RecoveryRefused(_) => None,
    }
}

#[test]
fn a_broken_branch_log_is_a_fault_and_an_unsupported_write_is_a_refusal() {
    let refusal = |error| unrecorded(&AdminError::History(error));
    assert_eq!(refusal(HistoryError::InvalidBranch), None);
    assert_eq!(
        refusal(HistoryError::UnsupportedOverlay),
        Some(call::Reason::unsupported(Unsupported::Branch))
    );
}

/// Whether the sender may not learn what became of the event.
fn undisclosed(decision: &EventOutcome) -> bool {
    matches!(
        decision,
        EventOutcome::Invocation { receipt, .. }
            if matches!(receipt.disposition, Disposition::Undisclosed)
    )
}

impl super::Worker {
    /// The label classes for what a delegate writes for `actor`.
    fn delegate_labels(
        actor: PrincipalId,
        provenance: Option<&commonfabric_core_store::space::Provenance>,
    ) -> Vec<commonfabric_core_kernel::Label> {
        provenance
            .map(|p| crate::exec_core::delegate_labels(actor, p.delegate).to_vec())
            .unwrap_or_default()
    }
}

impl Live {
    /// Re-admits a branch gesture under a separate retry scope so an
    /// interrupted merge can resume without repeating a committed prefix.
    pub(in crate::directory) fn replay(
        &mut self,
        peer: &Peer,
        step: &commonfabric_core_exec::space_instance::MergeStep<'_>,
        branch: u64,
        settings: &CreationPolicy,
    ) -> Result<EventOutcome, AdminError> {
        let event = step.event();
        let generation = self.generation;
        let store = step.store(&mut self.core);
        let worker = &mut self.application;
        use commonfabric_core_exec::space_instance::role;
        let invalid = binding::Error::Format("Invalid branch application input");
        let unlabeled = || binding::Error::Format("Cannot register the audiences of a page");
        let Some((&instance, verb)) = event.target.split_first_chunk::<32>() else {
            return Err(ReasonClass::Invalid.into());
        };
        let Some(argument) = event.arguments.first() else {
            return Err(ReasonClass::Invalid.into());
        };
        let EventOutcome::Invocation { receipt, .. } = &event.outcome else {
            return Err(ReasonClass::Invalid.into());
        };
        if matches!(receipt.disposition, Disposition::PlanChanged) {
            return Ok(event.outcome.clone());
        }
        let signed = store.read(|s| commonfabric_core_store::signers::for_event(s, event))?;
        // A legacy invocation envelope identifies the space and session slot.
        // Only the authenticated signer record identifies the device (IDENT-4).
        let signing_key = signed
            .as_ref()
            .map(|proof| commonfabric_core_identity::did_from_public_key(&proof.key).digest());
        let actor = PrincipalId(event.principal);
        let hash = PlanHash(event.plan_hash);
        let id = commonfabric_core_ir::identity::Id::from_bytes(instance);
        let claims = super::Worker::delegate_labels(actor, event.provenance.as_ref());
        if !claims.is_empty() {
            LabelStore::open(store)
                .and_then(|mut labels| labels.intern_labels(store, &claims))
                .map_err(|_| binding::Error::Format("Cannot record a delegate's label"))?;
        }
        let mut installed = match delayed(
            self.reader.get_mut(),
            store,
            &worker.plans,
            id,
            actor,
            hash,
            || following::plan_lock(store, hash),
        )
        .map_err(|_| binding::Error::Format("Cannot read replay installation"))?
        {
            Delayed::Ready(installed) => installed,
            Delayed::Refused => return Err(ReasonClass::Unavailable.into()),
            Delayed::Gone => return Err(ReasonClass::NotFound.into()),
        };
        let (&number, owner) = verb.split_first_chunk::<4>().ok_or(ReasonClass::Invalid)?;
        let verb = u32::from_le_bytes(number);
        let owning_row = match owner {
            [] => None,
            bytes => Some(bytes.try_into().map_err(|_| invalid)?),
        };
        let (handler, required) = if event.arguments.len() == 4 {
            let handler = HandlerId(verb);
            if !peer.verified.unrestricted() || peer.session.acts_for {
                return Err(ReasonClass::SCOPE.into());
            }
            // A merge has only the values of the tab that merges.
            if actor != peer.session.principal {
                return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
            }
            if !installed
                .plan
                .handlers
                .get(&handler)
                .is_some_and(|h| h.bound)
            {
                return Err(ReasonClass::NotFound.into());
            }
            installed.ui = Some(
                Ui::load(store, &installed.plan, installed.hash, instance)
                    .ok_or(ReasonClass::NotFound)?,
            );
            (handler, Role::Owner)
        } else {
            verb_access(peer, verb, &installed.plan, store.members(), None)?
        };
        if !peer.active() || peer.verified.live(now()).is_err() {
            return Err(ReasonClass::ENDED.into());
        }
        let needed = required;
        let person = role(store.members(), actor);
        if person.is_none_or(|role| role < needed) {
            return Err(ReasonClass::missing_role(person, needed).into());
        }
        // A role can name other people here than it did on the branch.
        if !installed.plan.policies.is_empty() {
            let mut labels = LabelStore::open(store).map_err(|_| unlabeled())?;
            let roles = store.read(|s| {
                super::stored_roles(s, &worker.plans, &installed, id, &mut labels, |_| {})
            })?;
            let roles = super::inputs::people(roles);
            let missing = super::unregistered_audiences(
                worker.space_id,
                &installed.plan,
                &roles,
                actor,
                &labels,
            )
            .map_err(|_| unlabeled())?;
            if !missing.is_empty() {
                labels
                    .intern_labels(store, &missing)
                    .map_err(|_| unlabeled())?;
            }
        }
        let time = worker.sequencing.event_time(store)?;
        let key = crate::directory::branch::merge_key(branch, event);
        let target = EventTarget {
            instance,
            handler: verb,
            owning_row,
        };
        worker
            .replenish(store)
            .map_err(|_| binding::Error::Format("Cannot reserve replay ingress"))?;
        let entry = match worker
            .admission
            .as_mut()
            .ok_or(binding::Error::Format("Missing replay admission"))?
            .admit(actor, target, Some(key.clone()), now() as i64, now() as i64)?
        {
            Some(Admission::New(entry)) => entry,
            Some(Admission::Redelivery { outcome, .. }) => {
                return Ok(EventOutcome::decode(&outcome).map_err(binding::Error::from)?);
            }
            _ => return Err(binding::Error::Format("Missing replay admission").into()),
        };
        let message = EventMessage {
            client_event_id: key,
            space: vec![],
            instance: instance.to_vec(),
            plan: Some(event.plan_hash),
            handler: verb,
            created_at_ms: time as f64,
            owning_row: owning_row.map(|id| id.to_vec()),
            arguments: argument.value.clone(),
            evidence: event.evidence.clone(),
            dependencies: vec![],
            session_values: if installed.ui.is_some() {
                event.arguments[1].value.clone()
            } else {
                vec![]
            },
            statement: vec![],
        };
        let queued = entry.queue(
            hash.0,
            event.arguments[..if installed.ui.is_some() { 2 } else { 1 }].to_vec(),
            event.evidence.clone(),
            time,
            event.random_seed,
        );
        // run opens the read snapshot after the writes above so the caller
        // and all its receivers see the newly registered audiences.
        let mut execution = self.execution();
        execution.replaying = true;
        // A branch accepts no evidence of a review, so a merge has none either.
        let needs_review = settings.requires_review(installed.hash, &installed.plan, handler);
        let mut prepared = (!needs_review)
            .then_some(())
            .ok_or_else(call::Reason::evidence)
            .and_then(|()| {
                execution.run(
                    Input::Verb(
                        peer,
                        &message,
                        required,
                        Origin::Replay {
                            signer: signing_key,
                            delegate: event.provenance.as_ref().map(|p| p.delegate),
                        },
                    ),
                    &installed,
                    instance,
                    handler,
                    &queued,
                    &self.application.effects,
                )
            })
            .unwrap_or_else(|reason| {
                (
                    EventOverlay::new(invocation(
                        generation,
                        &message,
                        Disposition::Refused {
                            reason: budget_reason(reason, execution.over_day.get()),
                        },
                        false,
                    )),
                    vec![],
                    Effects::default(),
                )
            });
        let store = step.store(&mut self.core);
        let worker = &mut self.application;
        let caller = Caller {
            peer,
            message: Some(&message),
            generation,
            signed: signed.as_ref(),
            replay: Some(event),
        };
        if prepared.0.commit_decision.applied()
            && causes_rules(&prepared.0, &prepared.1, &prepared.2)
        {
            issues::stage_replay(
                worker,
                store,
                caller.writer(),
                &queued,
                (instance, installed.hash),
                &mut prepared.0,
            )?;
            for (target, plan) in prepared.2.others() {
                if *target != instance {
                    issues::stage_replay(
                        worker,
                        store,
                        caller.writer(),
                        &queued,
                        (*target, plan.hash),
                        &mut prepared.0,
                    )?;
                }
            }
        }
        let mut sender = calls::Sender::acting(caller.writer(), 0);
        sender.key = signing_key.map(|key| did(&key));
        let report = worker.commit_background(
            store,
            generation,
            Some(&installed.plan),
            target,
            queued,
            prepared,
            Some(caller),
            sender,
            Some(peer),
        )?;
        worker.pending |= !report.outbox.is_empty();
        worker
            .replenish(store)
            .map_err(|_| binding::Error::Format("Cannot reserve ingress after replay"))?;
        Ok(report
            .outcomes
            .into_iter()
            .next()
            .ok_or(binding::Error::Format("Missing replay outcome"))?
            .1)
    }
}

pub(super) fn authored(actor: PrincipalId) -> commonfabric_core_kernel::Label {
    client::supplied_label(did(&actor.0))
}

impl Live {
    /// Checks a transient editor change against the mounted session fields.
    fn refresh_controls(
        &self,
        peer: &Peer,
        message: &EventMessage,
        instance: [u8; 32],
        installed: &InstancePlan,
        branch: Option<u64>,
    ) -> Option<(super::bindings::Controls, u64)> {
        if message.evidence.is_some() || message.owning_row.is_some() {
            return None;
        }
        // The mounted views and their input bindings identify the session
        // fields. A refresh neither selects a list row nor reads its values.
        let projection = self.execution().project_with(
            peer.session.principal,
            Some(peer),
            instance,
            installed,
            false,
            &mut commonfabric_core_kernel::LabelDictionary::new(),
            Some(super::cursor::Named::rows(Default::default())),
            peer.limit(self).as_ref(),
        )?;
        let plan = &installed.plan;
        let controllers = self
            .subscribers
            .get(&peer.id)
            .into_iter()
            .flat_map(|subscriber| &subscriber.demands)
            .filter(|(_, demand)| demand.branch == branch)
            .filter_map(|(&sub, demand)| {
                demand
                    .application
                    .as_ref()?
                    .controllers(sub, instance, installed)
            })
            .flatten();
        let web = plan
            .interface
            .presentations
            .is_empty()
            .then(|| crate::http::root_view(plan))
            .flatten();
        let fields = client::views::session_fields(
            plan,
            &projection.policy,
            web.into_iter().chain(controllers).chain(
                self.engine
                    .as_ref()
                    .filter(|_| branch.is_none())
                    .into_iter()
                    .flat_map(|engine| {
                        engine.mounted_controllers(peer, instance, installed.hash, plan)
                    }),
            ),
        );
        let edits = super::bindings::checked_controls(
            plan,
            &projection.policy,
            &fields,
            &message.session_values,
            &projection.labels,
        )?;
        (!edits.is_empty()).then_some((edits, projection.positions.space))
    }
}

// Charge the exact transcript and labeled disclosure submitted to the
// sequencer, including on a WAL-budget retry.
fn admit_review(
    event: &mut QueuedEvent,
    payload: &[u8],
    slice: &[u8],
    paired: Option<usize>,
    signature: usize,
) -> Option<Outcome> {
    let mut evidence = b"CFRE\x01".to_vec();
    evidence.extend((payload.len() as u32).to_le_bytes());
    evidence.extend(payload);
    evidence.extend(slice);
    event.evidence = Some(evidence);
    submission_budget(paired, event.byte_len(), signature)
}

#[test]
fn oversized_render_slice_is_an_event_budget_refusal() {
    let mut event = QueuedEvent {
        ingress: 1,
        principal: [0; 32],
        target: vec![],
        retry_key: None,
        plan_hash: [0; 32],
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 0,
        random_seed: [0; 32],
        provenance: None,
    };
    let limit = BatchLimits::default().max_bytes;
    for paired in [None, Some(128)] {
        assert!(
            matches!(admit_review(&mut event,b"signed",&vec![0;limit],paired,64),Some(Outcome::Rejected{reason}) if reason==call::ReceivedReason::from(call::Reason::limited(call::Limit::EventBytes, limit as u64)))
        );
    }
}

/// SERVER-22 charges the detached proof to each logged invocation.
fn submission_budget(burst: Option<usize>, send: usize, signature: usize) -> Option<Outcome> {
    let limit = BatchLimits::default().max_bytes;
    (burst
        .unwrap_or_default()
        .saturating_add(send)
        .saturating_add(signature.saturating_mul(if burst.is_some() { 2 } else { 1 }))
        > limit)
        .then(|| Outcome::rejected(call::Reason::limited(call::Limit::EventBytes, limit as u64)))
}

#[test]
fn expired_pair_refuses_both_then_another_writer_indexes_a_setter_despite_send_refusal()
-> HostResult<()> {
    use crate::exec_core::{
        assert_matches_scan, empty,
        fixture::{KEY, QUERY, REL},
        search_plan,
    };
    use commonfabric_core_abi::session::{ClientKind, Control, Open};
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_store::events::IngressReservations;
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("db"))?;
    let plan = search_plan();
    let hash = executable_hash(&plan).unwrap();
    store.install_plan(&plan)?;
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let auth = crate::auth::Auth::new(SigningKey::from_seed(&[99; 32]), Default::default())?;
    let mut sequencing = super::Sequencing::default();
    let mut ids = IngressReservations::open(&mut store, 16.try_into()?, 0, |_| Ok(()))?;
    ids.take_block(&mut store)?;
    ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Default::default())?;
    for n in [1u8, 2] {
        let key = SigningKey::from_seed(&[n; 32]);
        let actor = key.did().digest();
        let nonce = [n; 16];
        let authority = "example.com";
        let open = Open {
            kind: ClientKind::Row,
            understands: vec!["base".into()],
            requires: vec![],
            client_nonce: nonce,
            keys: vec![],
            signing_key: key.public_key().to_vec(),
            signature: crate::lifecycle::open_proof(&key, &nonce, auth.identity(), authority)
                .unwrap(),
            chain: vec![],
            scope: None,
            client: None,
        };
        let (mut lease, Control::Welcome { renewal_nonce, .. }) = auth
            .deployment
            .open(&nonce, authority, open, None, &mut Default::default())
            .unwrap()
        else {
            panic!()
        };
        let (peer, _out) = Peer::channel(
            (
                lease.public_id,
                commonfabric_core_address::parse_strict("cf://example.com")
                    .unwrap()
                    .authority()
                    .clone(),
            ),
            true,
            Default::default(),
            commonfabric_core_exec::space_instance::Session {
                principal: PrincipalId(actor),
                session_signing_key: actor,
                acts_for: false,
            },
            lease.verified().unwrap(),
            auth.sessions(),
            lease.token,
        );
        let queued = |i: u8| QueuedEvent {
            ingress: i.into(),
            principal: actor,
            target: EventTarget {
                instance: [5; 32],
                handler: i.into(),
                owning_row: None,
            }
            .encode(),
            retry_key: Some(vec![i; 32]),
            plan_hash: hash.0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: now() as i64,
            random_seed: [i; 32],
            provenance: None,
        };
        let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let mut row = empty([n; 32], [0; 32], 0, &store.indexes(relation)?);
        row.fields.insert(
            KEY.0,
            commonfabric_core_store::schema::Value::text(&"alpha".into()),
        );
        edit.upserts.push((relation, row));
        let send = EventOverlay::new(if n == 1 {
            EventOutcome::Accepted(vec![])
        } else {
            EventOutcome::Refused(RefusalReason::from(ReasonClass::Evidence))
        });
        assert!(peer.registered());
        assert!(peer.active());
        if n == 1 {
            let sig = key
                .try_sign_cose(&crate::lifecycle::renew_bytes(&renewal_nonce))
                .unwrap();
            lease.renew(&sig, 0).unwrap();
            assert!(!peer.registered());
            assert!(!peer.active());
        }
        let (report, _) = commit_batch(
            None,
            Some((queued(n * 2 - 1), edit)),
            &mut store,
            &mut sequencing,
            &Registry::default(),
            Some(&plan),
            queued(n * 2),
            (send, vec![], Effects::default()),
            Some(Caller {
                peer: &peer,
                message: None,
                generation: 1,
                signed: None,
                replay: None,
            }),
        )?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.outcomes[0].1.applied(), n == 2);
        assert!(!report.outcomes[1].1.applied());
        assert_eq!(store.read(|s| s.get(relation, &[n; 32]))?.is_some(), n == 2);
    }
    let site = store
        .read(|s| ExecSpaceCore::directory_site(s, &plan, hash, QUERY))?
        .unwrap();
    let site = site.for_owners([[0; 32]].into());
    assert_matches_scan(&store, &plan, &[(QUERY, site)].into(), Some(1));
    Ok(())
}
