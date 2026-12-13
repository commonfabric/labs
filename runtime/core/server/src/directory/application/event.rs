//! Executes an installed verb and commits its row changes and invocation
//! receipt in a single sequencer turn.

use super::{Live, Peer, Projection, admission, owner};
use crate::{
    HostResult,
    auth::did,
    connectors::{OutboxDispatcher, Registry},
    describe::verb_roles,
    directory::{CreationPolicy, views::InstancePlan},
    lifecycle::now,
    protocol::{Disposition, EventMessage, Outcome, ReasonClass, call},
    queue::rejected,
};
use commonfabric_core_exec::{
    Datum, Value,
    client::{self, BrowserSession},
    eval::Evaluator,
    outbox::{OutboxCheck, OutboxRequest, OutboxResponse, ResponseEvent},
    runtime::{Change, Destination, WritePolicy, apply_rows},
    space_instance::{PrincipalId, Role, SpaceInstance},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::{Admission, EventTarget, pending_internal},
    log::{EventOutcome, LoggedArgument, RefusalReason},
    schema::{Index, RelationKey},
    sequencer::{BatchLimits, BatchOptions, BatchReport, EventOverlay, QueuedEvent, Sequencer},
};
use std::collections::BTreeMap;

type Prepared = (EventOverlay, Vec<OutboxRequest>);

enum Input<'a> {
    Verb(&'a Peer, &'a EventMessage, Role),
    Response(&'a ResponseEvent),
}

impl Live {
    pub(in crate::directory) fn application_event(
        mut self,
        peer: &Peer,
        message: &EventMessage,
        settings: &CreationPolicy,
        registry: &Registry,
        branch: Option<u64>,
    ) -> HostResult<(Self, Outcome, bool)> {
        let actor = peer.session.principal;
        let Some((instance, installed, handler, required)) = self.authorize(peer, message, branch)
        else {
            return Ok((self, rejected(ReasonClass::Policy), false));
        };
        if !matches!(message.session_values.as_slice(), [] | [0, 0, 0, 0])
            || message.owning_row.is_some()
            || !message.dependencies.is_empty()
            || message.client_event_id.len() < 16
        {
            return Ok((self, rejected(ReasonClass::Invalid), false));
        }
        let target = EventTarget {
            instance,
            handler: message.handler,
            owning_row: None,
        };
        let lookup = |live: &Self, id| {
            live.core
                .branch_receipt(actor, id, target, &message.client_event_id)
                .map_err(|_| "Branch lookup failed")
        };
        if let Some(id) = branch
            && let Some(receipt) = lookup(&self, id)?
        {
            let mut outcome = Outcome::Receipt(receipt);
            self.filter_receipt(actor, message, &mut outcome)?;
            return Ok((self, outcome, false));
        }
        let time = (now() / 1000 * 1000) as i64;
        let Some(decision) = self.application.admission.admit(
            actor,
            target,
            branch.is_none().then(|| message.client_event_id.clone()),
            message.created_at_ms as i64,
            time,
        )?
        else {
            return Err("Missing ingress reservation".into());
        };
        let mut changed = false;
        let outcome = match decision {
            Admission::Redelivery { outcome, .. } => {
                let EventOutcome::Invocation { receipt, .. } = EventOutcome::decode(&outcome)?
                else {
                    return Err("Missing invocation receipt".into());
                };
                Outcome::Receipt(receipt)
            }
            Admission::Refused(_) => return Ok((self, rejected(ReasonClass::Expired), false)),
            Admission::InFlight { .. } => return Err("Unexpected concurrent admission".into()),
            Admission::New(entry) => {
                let mut seed = [0; 32];
                getrandom::fill(&mut seed)?;
                let queued = entry.queue(
                    installed.hash.0,
                    vec![LoggedArgument {
                        value: message.arguments.clone(),
                        label: self.application.public,
                    }],
                    message.evidence.clone(),
                    time,
                    seed,
                );
                let limits = BatchLimits::default();
                let prepared = if queued.byte_len() > limits.max_bytes {
                    Err(ReasonClass::Budget)
                } else {
                    self.run(
                        Input::Verb(peer, message, required),
                        &installed,
                        instance,
                        handler,
                        &queued,
                        registry,
                    )
                };
                // Each admission consumes one ingress. Both writers replenish
                // the same reservation only after the durable decision.
                let (mut store, outcome) = match (prepared, installed.branch) {
                    (Err(class), _) => (self.core.into_store()?, rejected(class)),
                    (Ok(_), Some(_)) if !peer.active() => {
                        (self.core.into_store()?, rejected(ReasonClass::Policy))
                    }
                    (Ok((overlay, _)), Some((view, mut image))) => {
                        let id = view.branch_id;
                        image.stage(&overlay);
                        image
                            .save(&self, id)
                            .map_err(|_| "Branch index write failed")?;
                        self.core
                            .branch_event(peer.session, id, queued, overlay)
                            .map_err(|_| "Branch commit failed")?;
                        // The store can refuse a proposed overlay under live floors.
                        let receipt = lookup(&self, id)?.ok_or("Missing branch receipt")?;
                        changed = matches!(
                            receipt.disposition,
                            Disposition::Committed { .. } | Disposition::Undisclosed
                        );
                        (self.core.into_store()?, Outcome::Receipt(receipt))
                    }
                    (Ok(overlay), None) => {
                        let mut store = self.core.into_store()?;
                        let report = commit(
                            &mut store,
                            registry,
                            queued,
                            overlay,
                            Some((peer, message, self.generation)),
                        )?;
                        let Some((_, EventOutcome::Invocation { receipt, .. })) =
                            report.outcomes.into_iter().next()
                        else {
                            return Err("Missing application receipt".into());
                        };
                        self.application.pending |= !report.outbox.is_empty();
                        changed = !report.changed.is_empty();
                        (store, Outcome::Receipt(receipt))
                    }
                };
                self.application.admission = admission(&mut store)?;
                self.core = SpaceInstance::open(store, settings.sender_role)?;
                settings.configure(&mut self.core);
                outcome
            }
        };
        let mut outcome = outcome;
        self.filter_receipt(actor, message, &mut outcome)?;
        Ok((self, outcome, changed))
    }

    fn filter_receipt(
        &mut self,
        actor: PrincipalId,
        m: &EventMessage,
        outcome: &mut Outcome,
    ) -> HostResult<()> {
        if let Outcome::Receipt(receipt) = outcome {
            self.application.receipts.deliver(
                actor,
                m.instance.as_slice().try_into()?,
                m.outcome_target().ok_or("Invalid invocation site")?,
                receipt,
            )?;
        }
        Ok(())
    }

    fn authorize(
        &self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
    ) -> Option<([u8; 32], InstancePlan, HandlerId, Role)> {
        let instance = m.instance.as_slice().try_into().ok()?;
        let installed = self.instance_plan(peer, instance, branch)?;
        let plan = &installed.plan;
        let verb = VerbId(m.handler);
        let export = plan.interface.verbs.get(&verb)?;
        let handler = export.handler;
        let required = verb_roles(plan)?
            .get(&verb)
            .copied()
            .unwrap_or(Role::Writer);
        if peer.verified.bounded()
            || plan.handlers.get(&handler)?.exported_verb != Some(verb)
            || peer.access(self)? < required
            || !self
                .core
                .admits_verb(peer.session.principal, Some(required))
            || !peer.verified.permits(
                plan.header.lineage.0,
                &String::from_utf16(&export.name.current.to_utf16()).ok()?,
            )
            || (peer.session.acts_for && m.evidence.is_some())
        {
            return None;
        }
        Some((instance, installed, handler, required))
    }

    fn run(
        &self,
        input: Input<'_>,
        installed: &InstancePlan,
        instance: [u8; 32],
        handler: HandlerId,
        event: &QueuedEvent,
        registry: &Registry,
    ) -> Result<Prepared, ReasonClass> {
        let plan = &installed.plan;
        let verified =
            commonfabric_core_verify::verify_plan(plan).map_err(|_| ReasonClass::Invalid)?;
        let actor = PrincipalId(event.principal);
        let declined = |d| {
            let outcome = match input {
                Input::Verb(_, m, _) => invocation(self.generation, m, d, false),
                Input::Response(_) => {
                    EventOutcome::Refused(RefusalReason::class(ReasonClass::Policy))
                }
            };
            Ok((EventOverlay::new(outcome), vec![]))
        };
        let (peer, definition, required) = match input {
            Input::Verb(peer, m, required) => {
                let definition = verified
                    .session_handler(handler)
                    .ok_or(ReasonClass::NotFound)?;
                if m.plan.is_some_and(|hash| hash != installed.hash.0) {
                    return declined(Disposition::PlanChanged);
                }
                if m.evidence.is_some() {
                    return declined(Disposition::Refused {
                        reason: call::Reason::new(ReasonClass::Evidence),
                    });
                }
                (Some(peer), definition, required)
            }
            Input::Response(_) => (
                None,
                plan.handlers.get(&handler).ok_or(ReasonClass::NotFound)?,
                Role::Writer,
            ),
        };
        let Projection {
            policy,
            session,
            mut world,
            mut labels,
            positions,
            classes,
        } = self
            .project_for(actor, peer, instance, installed)
            .ok_or(ReasonClass::NotFound)?;
        // Branches stage local edits. Only a live installation can send.
        if installed.branch.is_none() {
            for (&id, effect) in &plan.effects {
                if let Some((sink, _)) = registry.binding(installed.hash, id, &effect.sink)
                    && (!effect.repeatable || sink.repeatable)
                {
                    let ceiling = labels
                        .intern(commonfabric_core_kernel::Label {
                            confidentiality: sink.ceiling.clone(),
                            ..Default::default()
                        })
                        .map_err(|_| ReasonClass::Policy)?;
                    world.destinations.insert(
                        Destination::Effect(id),
                        WritePolicy {
                            ceiling,
                            integrity: None,
                        },
                    );
                }
            }
        }
        let (caller, display) = policy.session(&session, 0, &labels)?;
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &verified,
            &world,
            &caller,
            &self.application.identity,
            &query_bindings,
            &authority,
        );
        let argument = match input {
            Input::Verb(_, m, _) => {
                let argument =
                    commonfabric_core_abi::event_arguments(&m.arguments, &labels.public())
                        .ok_or(ReasonClass::Invalid)?;
                client::event_relations(plan, definition.argument_row_type, &argument)
                    .ok_or(ReasonClass::Invalid)?;
                argument
            }
            Input::Response(response) => {
                let shape = classes
                    .class_shape(response.label)
                    .filter(|l| l.exchange_units().is_empty())
                    .ok_or(ReasonClass::Policy)?;
                let label = labels
                    .intern(commonfabric_core_kernel::Label {
                        confidentiality: shape.confidentiality().to_vec(),
                        integrity: shape.integrity().to_vec(),
                    })
                    .map_err(|_| ReasonClass::Policy)?;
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
        let mut args = vec![argument];
        for &input in definition.state.values() {
            args.push(evaluator.input(input, &mut labels)?)
        }
        let (run, mut disposition) = match evaluator.invoke(
            handler,
            args,
            event.ingress,
            &mut labels,
            1_000_000,
            &display,
        ) {
            Ok(run) => run,
            Err(d) => return declined(d),
        };
        let writes = run
            .changes
            .iter()
            .map(|e| labels.resolve(&e.label))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ReasonClass::Policy)?;
        self.core
            .check_sender_commit(actor, Some(required), writes, |owner, label| {
                policy
                    .session(
                        &BrowserSession {
                            id: vec![],
                            principal: did(&owner.0),
                        },
                        0,
                        &labels,
                    )
                    .is_ok_and(|(_, display)| display.allows(label))
            })?;
        let class = |label: &commonfabric_core_kernel::TimedLabel| {
            classes
                .find_class(labels.resolve(label).map_err(|_| ReasonClass::Policy)?)
                .ok_or(ReasonClass::Policy)
        };
        let mut ordinals = BTreeMap::<EffectId, u64>::new();
        let mut requests = Vec::new();
        let mut changed = std::collections::BTreeSet::new();
        for entry in &run.changes {
            match &entry.change {
                Change::Create(key, _)
                | Change::Remove(key)
                | Change::Set(key, ..)
                | Change::MoveAfter(key, _) => {
                    changed.insert(key.clone());
                }
                Change::Enqueue(id, payload) if installed.branch.is_none() => {
                    let effect = &plan.effects[id];
                    let (sink, binding) = registry
                        .binding(installed.hash, *id, &effect.sink)
                        .ok_or(ReasonClass::Policy)?;
                    let ordinal = ordinals.entry(*id).or_default();
                    requests.push(OutboxRequest {
                        sink_id: sink.sink_id,
                        site: binding.site,
                        ordinal: *ordinal,
                        payload_bytes: match &*payload.value {
                            Value::Bytes(v) => v.0.clone(),
                            Value::Text(v) => v.index_key().to_vec(),
                            _ => return Err(ReasonClass::Invalid),
                        },
                        request_label: class(&payload.label)?,
                        branch_label: class(&entry.label)?,
                        grant: binding.grant,
                        expires_at_ms: event
                            .admitted_at_ms
                            .checked_add(binding.lifetime.as_millis() as i64)
                            .ok_or(ReasonClass::Invalid)?,
                        response_target: EventTarget {
                            instance,
                            handler: effect.receiver.0,
                            owning_row: None,
                        },
                    });
                    *ordinal += 1;
                }
                _ => return Err(ReasonClass::Policy),
            }
        }
        let previous = world.row_order.clone();
        apply_rows(&mut world, &run.changes, &policy.partition.to_le_bytes());
        changed.extend(
            world
                .row_order
                .iter()
                .filter(|(k, v)| previous.get(k).map(|p| p.0) != Some(v.0))
                .map(|(k, _)| k.clone()),
        );
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let mut space = false;
        let mut user = false;
        let relation_key = |relation| RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let mut branch_rows = if let Some((view, _)) = &installed.branch {
            let clearance = crate::describe::clearance(actor, &classes);
            let keys = changed
                .iter()
                .map(|k| (relation_key(k.relation), *k.id.as_bytes()));
            let rows = self
                .core
                .branch_rows(actor, view.branch_id, &clearance, keys)
                .map_err(|_| ReasonClass::NotFound)?;
            Some(
                rows.into_iter()
                    .map(|(key, row)| ((key, row.id), row))
                    .collect::<BTreeMap<_, _>>(),
            )
        } else {
            None
        };
        for k in changed {
            let relation = relation_key(k.relation);
            let def = &plan.relations[&k.relation];
            let partition = match def.scope {
                Scope::PerSpace => {
                    space = true;
                    0
                }
                Scope::PerUser => {
                    user = true;
                    policy.partition
                }
                Scope::PerSession => return Err(ReasonClass::Policy),
            };
            let id = *k.id.as_bytes();
            let owner = owner(instance, actor.0, def.scope);
            let previous = if let Some(rows) = &mut branch_rows {
                rows.remove(&(relation, id))
            } else {
                self.reader
                    .borrow_mut()
                    .read(|s| s.get(relation, &id))
                    .map_err(|_| ReasonClass::Invalid)?
            };
            if previous
                .as_ref()
                .is_some_and(|r| r.owner != owner || r.partition != partition)
            {
                return Err(ReasonClass::NotFound);
            }
            let Some(row) = world.rows.get(&k) else {
                if previous.is_some() {
                    overlay.deletes.push((relation, id))
                }
                continue;
            };
            let public = self.application.public;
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
            stored.fields.clear();
            stored.field_labels.clear();
            stored.labels.existence = class(&row.existence)?;
            for (&field, v) in &row.fields {
                stored.field_labels.insert(field.0, class(&v.label)?);
                if !matches!(*v.value, Value::Undefined) {
                    stored.fields.insert(
                        field.0,
                        client::encode_field(plan, def.fields[&field].ty.ty, v)?,
                    );
                }
            }
            overlay.upserts.push((relation, stored));
        }
        if let Disposition::Committed {
            positions: next, ..
        } = &mut disposition
        {
            next.space = positions.space + u64::from(space || installed.branch.is_some());
            next.user = user.then(|| positions.user.unwrap_or_default() + 1);
        }
        if let Input::Verb(_, m, _) = input {
            overlay.commit_decision = invocation(self.generation, m, disposition, true);
        }
        Ok((overlay, requests))
    }
}

struct Response {
    queued: QueuedEvent,
    target: EventTarget,
    result: ResponseEvent,
    request: commonfabric_core_store::outbox::Request,
}

impl Response {
    // Only the durable internal event can reach a private receiver. Resolve
    // the plan through its causing batch, independent of any live socket.
    fn pending(dispatcher: &OutboxDispatcher) -> HostResult<Vec<Self>> {
        let outbox = dispatcher.outbox();
        let mut reader = outbox.store().reader()?;
        let mut replies = Vec::new();
        for pending in reader.read(pending_internal)? {
            let event = pending.event;
            let Some(result) = outbox.response_for_ingress(event.ingress())? else {
                continue;
            };
            let request = outbox
                .request(result.request_id)?
                .ok_or("Missing effect request")?;
            let target = event.target();
            if pending.causing_batch != Some(request.batch)
                || request.principal != event.principal()
                || target.instance != request.binding.instance
                || target.handler != request.binding.handler
                || target.owning_row.is_some()
                || request.binding.owning_row.is_some()
            {
                return Err("Mismatched effect response".into());
            }
            let origin = reader
                .read(|s| {
                    commonfabric_core_store::log::read_batch(
                        s,
                        s.image_positions()?.generation,
                        request.batch,
                    )
                })?
                .ok_or("Missing effect batch")?;
            let [source] = origin.events.as_slice() else {
                return Err("Ambiguous effect batch".into());
            };
            if !source.outcome.applied()
                || source.principal != request.principal.0
                || !source.target.starts_with(&target.instance)
            {
                return Err("Invalid effect origin".into());
            }
            let mut random_seed = [0; 32];
            getrandom::fill(&mut random_seed)?;
            let queued = QueuedEvent {
                ingress: event.ingress(),
                principal: event.principal().0,
                target: target.encode(),
                retry_key: None,
                plan_hash: source.plan_hash,
                arguments: vec![result.argument()?],
                evidence: None,
                admitted_at_ms: (now() / 1000 * 1000) as i64,
                random_seed,
            };
            replies.push(Self {
                queued,
                target,
                result,
                request,
            });
        }
        Ok(replies)
    }

    fn installation(&self, live: &Live, registry: &Registry) -> HostResult<Option<InstancePlan>> {
        let id = commonfabric_core_ir::identity::Id::from_bytes(self.target.instance);
        let actor = self.request.principal;
        if !live.core.live_instance(id) || !live.core.role(actor).is_some_and(Role::can_write) {
            return Ok(None);
        }
        let hash = PlanHash(self.queued.plan_hash);
        let mut reader = live.reader.borrow_mut();
        let Some(row) = reader.read(|s| s.instance(id))?.filter(|r| r.plan == hash) else {
            return Ok(None);
        };
        if let Some(class) = reader.read(|s| s.instance_label(id))? {
            let classes =
                reader.read(|s| Ok(commonfabric_core_store::labels::LabelStore::load(s)))??;
            let shape = classes.class_shape(class).ok_or("Missing instance label")?;
            if !shape.exchange_units().is_empty()
                || !crate::describe::clearance(actor, &classes).allows(shape)
            {
                return Ok(None);
            }
        }
        let bytes = reader
            .read(|s| s.plan_bytes(hash))?
            .ok_or("Missing effect plan")?;
        let plan = decode_executable(&bytes)?;
        if plan.header.lineage != row.lineage || executable_hash(&plan)? != hash {
            return Err("Invalid effect plan".into());
        }
        if !plan.effects.iter().any(|(&id, effect)| {
            effect.receiver.0 == self.target.handler
                && registry
                    .binding(hash, id, &effect.sink)
                    .is_some_and(|(sink, binding)| {
                        sink.sink_id == self.request.sink_id
                            && binding.grant == self.request.binding.grant
                    })
        }) {
            return Ok(None);
        }
        let lock = reader
            .read(|s| s.source_bundle(hash))?
            .and_then(|b| b.files)
            .map(|f| f.lock);
        Ok(Some(InstancePlan {
            plan,
            hash,
            lock,
            branch: None,
        }))
    }
}

impl Live {
    pub(in crate::directory) fn deliver(
        mut self,
        settings: &CreationPolicy,
        registry: &Registry,
        stop: &tokio_util::sync::CancellationToken,
    ) -> HostResult<Self> {
        let mut dispatcher =
            OutboxDispatcher::open(self.core.into_store()?, registry.specs().clone())?;
        let handle = tokio::runtime::Handle::current();
        let mut timer = None;
        let drive = std::future::poll_fn(|cx| {
            use std::task::Poll;
            let deadline = dispatcher.drive(registry, now() as i64, cx.waker())?;
            if let Some(expires) = deadline {
                let delay = expires.saturating_sub(now() as i64).max(0) as u64;
                let sleep = timer.insert(Box::pin(tokio::time::sleep(
                    std::time::Duration::from_millis(delay),
                )));
                if sleep.as_mut().poll(cx).is_ready() {
                    cx.waker().wake_by_ref();
                }
            } else if dispatcher.outbox().ready()?.is_empty() {
                return Poll::Ready(HostResult::Ok(()));
            }
            Poll::Pending
        });
        handle.block_on(async {
            tokio::select! {
                biased;
                _ = stop.cancelled() => Err("Directory stopped".into()),
                result = drive => result,
            }
        })?;
        let replies = Response::pending(&dispatcher)?;
        self.core = SpaceInstance::open(dispatcher.into_store(), settings.sender_role)?;
        settings.configure(&mut self.core);
        self.application.pending = false;
        for reply in replies {
            let prepared = match reply.installation(&self, registry)? {
                Some(installed) => self.run(
                    Input::Response(&reply.result),
                    &installed,
                    reply.target.instance,
                    HandlerId(reply.target.handler),
                    &reply.queued,
                    registry,
                ),
                None => Err(ReasonClass::Policy),
            }
            .unwrap_or_else(|class| {
                (
                    EventOverlay::new(EventOutcome::Refused(RefusalReason::class(class))),
                    vec![],
                )
            });
            let mut store = self.core.into_store()?;
            let report = commit(&mut store, registry, reply.queued, prepared, None)?;
            self.application.pending |= !report.outbox.is_empty();
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
            if !report.changed.is_empty() {
                self.publish_response(reply.target.instance)?;
            }
        }
        Ok(self)
    }
}

fn invocation(
    generation: u64,
    m: &EventMessage,
    disposition: Disposition,
    applied: bool,
) -> EventOutcome {
    EventOutcome::Invocation {
        receipt: Box::new(call::Outcome {
            event: Some(m.client_event_id.clone()),
            request: None,
            generation,
            disposition,
        }),
        applied,
    }
}

/// Admission and evaluation run under the directory lock. The authority
/// registry can also change independently between evaluation and commit.
fn commit(
    store: &mut Store,
    registry: &Registry,
    queued: QueuedEvent,
    (mut overlay, requests): Prepared,
    caller: Option<(&Peer, &EventMessage, u64)>,
) -> HostResult<BatchReport> {
    let limits = BatchLimits::default();
    let time = queued.admitted_at_ms;
    for (relation, stored) in &mut overlay.upserts {
        for index in store.indexes(*relation)? {
            let label = match index {
                Index::Inverse(f) => *stored
                    .field_labels
                    .get(&f)
                    .unwrap_or(&stored.labels.existence),
                _ => stored.labels.existence,
            };
            stored.visibility.insert(index, label);
        }
    }
    let mut sequencer = Sequencer::open(store, limits)?;
    let time = time.max(sequencer.coarse_time_ms());
    let mut prepared = Some((overlay, requests));
    let check = OutboxCheck {
        sinks: registry.specs(),
        subject: did,
    };
    Ok(check.submit(
        &mut sequencer,
        vec![queued],
        BatchOptions {
            coarse_time_ms: time,
            ..Default::default()
        },
        |_, _| {
            if let Some((peer, message, generation)) = caller
                && !peer.active()
            {
                return Ok((
                    EventOverlay::new(invocation(
                        generation,
                        message,
                        Disposition::Refused {
                            reason: call::Reason::new(ReasonClass::Policy),
                        },
                        false,
                    )),
                    vec![],
                ));
            }
            Ok(prepared.take().expect("single event"))
        },
    )?)
}
