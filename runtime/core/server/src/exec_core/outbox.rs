//! Admits bound effect sites and consumes their labeled internal responses
//! on the writer that owns the current installation.

use super::*;
use crate::connectors::{OutboxDispatcher, Registry};
use commonfabric_core_exec::{
    Datum,
    outbox::{OutboxCheck, OutboxRequest, OutboxResponse},
    runtime::{Destination, WritePolicy},
};
use commonfabric_core_store::{
    events::{EventTarget as Target, pending_internal},
    outbox::ResponseEvent,
};

impl Edits {
    /// Resolves both labels in the same dictionary used by the VM. The
    /// checked sequencer joins them and binds the grant inside the commit.
    fn requests(
        &mut self,
        registry: &Registry,
        verified: &VerifiedPlan,
        context: &RowContext,
        projection: &world::Projection,
        time: i64,
    ) -> HostResult<Vec<OutboxRequest>> {
        let plan = verified.executable();
        let class = |label: &commonfabric_core_kernel::TimedLabel| -> HostResult<u32> {
            let shape = projection.dictionary.resolve(label)?;
            context
                .labels
                .find_class(shape)
                .ok_or_else(|| "Uninstalled effect label".into())
        };
        let mut ordinals = BTreeMap::<EffectId, u64>::new();
        self.enqueues
            .drain(..)
            .map(|entry| {
                let Change::Enqueue(id, payload) = entry.change else {
                    unreachable!()
                };
                let effect = &plan.effects[&id];
                let (sink, binding) = registry
                    .binding(verified.hash(), id, &effect.sink)
                    .ok_or("Unbound effect")?;
                let ordinal = ordinals.entry(id).or_default();
                let bytes = match &*payload.value {
                    Value::Bytes(bytes) => bytes.0.clone(),
                    Value::Text(text) => text.index_key().to_vec(),
                    _ => return Err("Invalid connector payload".into()),
                };
                let request = OutboxRequest {
                    sink_id: sink.sink_id,
                    site: binding.site,
                    ordinal: *ordinal,
                    payload_bytes: bytes,
                    request_label: class(&payload.label)?,
                    branch_label: class(&entry.label)?,
                    grant: binding.grant,
                    expires_at_ms: time
                        .checked_add(binding.lifetime.as_millis().try_into()?)
                        .ok_or("Invalid request expiry")?,
                    response_target: Target {
                        instance: context.host.installations[&plan.header.lineage].owner,
                        handler: effect.receiver.0,
                        owning_row: None,
                    },
                };
                *ordinal += 1;
                Ok(request)
            })
            .collect()
    }
}

/// A response handler receives the terminal status and encoded connector
/// result. Every field carries the dispatcher's durable response class.
fn response_input(
    response: &ResponseEvent,
    projection: &mut world::Projection,
    labels: &LabelStore,
) -> HostResult<Datum> {
    let label = projection
        .dictionary
        .intern(portable_class(labels, response.label)?)?;
    let (status, bytes) = match &response.response {
        OutboxResponse::Ok(bytes) => (0, bytes.clone()),
        OutboxResponse::Error(_) => (1, Vec::new()),
        OutboxResponse::Unknown => (2, Vec::new()),
    };
    Ok(Datum::new(
        Value::Record(
            [
                (0, Datum::new(Value::Int(status), label.clone())),
                (1, Datum::new(Value::Bytes(Bytes(bytes)), label.clone())),
            ]
            .into(),
        ),
        label,
    ))
}

enum Input<'a> {
    Client(&'a AdmittedRequest),
    Response(&'a ResponseEvent),
    Demand(RuleId),
}

struct Invocation<'a> {
    actor: ActingSession,
    target: Target,
    input: Input<'a>,
    registry: &'a Registry,
    fuel: u64,
}

impl Invocation<'_> {
    fn run(
        &self,
        host: &BrowserBindings,
        verified: &VerifiedPlan,
        labels: &LabelStore,
        event: &QueuedEvent,
        overlay: &OverlayView,
    ) -> HostResult<(EventOverlay, Vec<OutboxRequest>)> {
        let plan = verified.executable();
        let root = host.root.as_ref().ok_or("Missing image")?;
        let decision = |disposition, applied| {
            EventOverlay::new(EventOutcome::Invocation {
                receipt: Box::new(call::Outcome {
                    event: event.retry_key.clone(),
                    request: None,
                    generation: root.positions().generation,
                    disposition,
                }),
                applied,
            })
        };
        if !role(self.actor.principal, &host.roots.roles).is_some_and(Role::can_write) {
            return Ok((decision(refused(ReasonClass::Policy), false), vec![]));
        }
        let policy = host.policy(plan, labels, self.actor, event.admitted_at_ms)?;
        let mut worlds = Worlds::default();
        let projection = worlds.project(
            verified,
            self.actor.principal,
            &policy,
            labels,
            root,
            Some(overlay),
        )?;
        let response = match self.input {
            Input::Response(response) => Some(response_input(response, projection, labels)?),
            _ => None,
        };
        let dictionary = &mut projection.dictionary;
        let world = &mut projection.world;
        host.roots.attach(self.actor, world);
        for (&id, effect) in &plan.effects {
            if let Some((sink, _)) = self.registry.binding(verified.hash(), id, &effect.sink)
                && (!effect.repeatable || sink.repeatable)
            {
                let ceiling = dictionary.intern(Label {
                    confidentiality: sink.ceiling.clone(),
                    ..Default::default()
                })?;
                world.destinations.insert(
                    Destination::Effect(id),
                    WritePolicy {
                        ceiling,
                        integrity: None,
                    },
                );
            }
        }
        let (session, viewer) =
            checked(policy.session(&browser(&host.connections, self.actor), 0, dictionary))?;
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            verified,
            world,
            &session,
            host.identity.as_ref().ok_or("Missing mint")?,
            &bindings,
            &authority,
        );
        let handler = HandlerId(self.target.handler);
        let mut fuel = self.fuel;
        let argument = match self.input {
            Input::Client(request) => {
                let message = &request.message;
                if verified.session_handler(handler).is_none()
                    || message.evidence.is_some()
                    || !message.dependencies.is_empty()
                    || message.owning_row.is_some()
                    || !message.session_values.is_empty()
                {
                    return Ok((decision(refused(ReasonClass::Invalid), false), vec![]));
                }
                commonfabric_core_abi::event_arguments(&message.arguments, &dictionary.public())
                    .ok_or("Invalid event argument")?
            }
            Input::Response(_) => response.unwrap(),
            Input::Demand(id) => {
                let rule = &plan.rules[&id];
                let mut counters = Default::default();
                let output =
                    checked(evaluator.query(rule.query, &[], dictionary, fuel, &mut counters))?;
                fuel = fuel.saturating_sub(counters.fuel_used);
                if output.rows.len() != 1
                    || output.existence != dictionary.public()
                    || output.rows[0].record.label != dictionary.public()
                {
                    return Ok((decision(refused(ReasonClass::Invalid), false), vec![]));
                }
                output.rows.into_iter().next().unwrap().record
            }
        };
        let mut args = vec![argument];
        for &input in plan.handlers[&handler].state.values() {
            args.push(checked(evaluator.input(input, dictionary))?);
        }
        let (run, mut disposition) =
            match evaluator.invoke(handler, args, event.ingress, dictionary, fuel, &viewer) {
                Ok(result) => result,
                Err(reason) => return Ok((decision(reason, false), vec![])),
            };
        if run
            .changes
            .iter()
            .any(|entry| matches!(entry.change, Change::SendMember(..)))
        {
            return Ok((decision(refused(ReasonClass::Policy), false), vec![]));
        }
        let mut edits = Edits::default();
        edits.apply(world, policy.partition, &run, None)?;
        let context = RowContext {
            host,
            actor: self.actor,
            labels,
            overlay,
        };
        let Ok(requests) = edits.requests(
            self.registry,
            verified,
            &context,
            projection,
            event.admitted_at_ms,
        ) else {
            return Ok((decision(refused(ReasonClass::Policy), false), vec![]));
        };
        if let Input::Demand(id) = self.input
            && requests.len() > plan.rules[&id].budget.effects as usize
        {
            return Ok((decision(refused(ReasonClass::Budget), false), vec![]));
        }
        let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
        edits.persist_rows(&context, plan, projection, &mut result)?;
        if let Disposition::Committed { positions, .. } = &mut disposition {
            let mut touched = result
                .upserts
                .iter()
                .map(|(_, row)| row.partition)
                .collect::<BTreeSet<_>>();
            for &(relation, id) in &result.deletes {
                if let Some(row) = overlay.get(relation, &id)? {
                    touched.insert(row.partition);
                }
            }
            positions.space = root.positions().space_position + u64::from(touched.contains(&0));
            if touched.contains(&policy.partition) {
                positions.user = Some(
                    root.positions()
                        .partitions
                        .get(&policy.partition)
                        .copied()
                        .unwrap_or(0)
                        + 1,
                );
            }
        }
        result.commit_decision = decision(disposition, true).commit_decision;
        Ok((result, requests))
    }
}

impl ExecSpaceCore {
    /// Commits one admitted event and refreshes the same checked recipients
    /// used by browser batches. Internal events never create client receipts.
    fn commit_effect(
        &mut self,
        resources: SpaceResources,
        event: QueuedEvent,
        call: Invocation,
    ) -> HostResult<BatchDelivery> {
        let seq = &mut *resources.sequencer;
        self.refresh_installation(seq.store())?;
        let hash = PlanHash(event.plan_hash);
        let verified = self
            .assets
            .installed_plan(hash)
            .ok_or("Unknown effect plan")?
            .installed
            .verified();
        let plan = verified.executable();
        if self.bindings.installations[&plan.header.lineage].owner != call.target.instance
            || event.target != call.target.encode()
            || event.principal != call.actor.principal.0
        {
            return Err("Invalid effect target".into());
        }
        let image = self.image.as_mut().ok_or("Missing image")?;
        let handler = plan
            .handlers
            .get(&HandlerId(call.target.handler))
            .ok_or("Missing effect handler")?;
        let mut required = BTreeSet::new();
        let summary = &handler.effects;
        required.extend(&summary.reads.relations);
        required.extend(&summary.creates);
        required.extend(&summary.removes);
        required.extend(
            summary
                .reads
                .fields
                .iter()
                .chain(&summary.writes)
                .map(|field| field.relation),
        );
        required.extend(
            self.bindings.installations[&plan.header.lineage]
                .inputs
                .values()
                .map(|v| v.relation),
        );
        let mut queries = summary.reads.queries.clone();
        if let Input::Demand(id) = call.input {
            queries.insert(plan.rules[&id].query);
        }
        for query in queries {
            required.extend(demand::collections(
                plan,
                plan.queries[&query].inputs.iter().cloned(),
            ));
        }
        world::promote(image, seq.store(), plan, required)?;
        self.bindings.publish(image.sequenced());
        let check = OutboxCheck {
            sinks: call.registry.specs(),
            subject: did,
        };
        let pending = text::Batch::default();
        let mut prepare = text::Prepare(self.bindings.text_sites(), &pending);
        let mut options = BatchOptions {
            coarse_time_ms: event.admitted_at_ms,
            ..Default::default()
        };
        let compact = seq.durable().batch.is_multiple_of(4);
        if !prepare.0.is_empty() {
            options.derive = Some(&mut prepare);
            options.write_plane = Some(Box::new(|w, _| pending.write(w, compact)));
        }
        let report = check.submit(seq, vec![event], options, |event, overlay| {
            call.run(&self.bindings, &verified, resources.labels, event, overlay)
                .map_err(|e| {
                    e.downcast::<binding::Error>()
                        .map(|e| *e)
                        .unwrap_or(binding::Error::Format("Cannot stage effect"))
                })
        })?;
        // OutboxCheck submits to the durable sequencer. Install only the
        // accepted rows, including their store-assigned versions.
        let changes = seq.store().reader()?.read(|snapshot| {
            report
                .changed
                .iter()
                .filter(|(k, _)| image.sequenced().relation(*k).is_some())
                .map(|&(relation, id)| {
                    Ok(match snapshot.get(relation, &id)? {
                        Some(row) => image::RowChange::Upsert {
                            relation,
                            row: Box::new(row.into()),
                        },
                        None => image::RowChange::Delete { relation, id },
                    })
                })
                .collect::<binding::Result<Vec<_>>>()
        })?;
        let head = &report.durable;
        image.sequence(image::DeltaBatch {
            positions: image::PositionDelta {
                generation: head.generation,
                batch: head.batch,
                space_position: head.space_position,
                partitions: head.partition_positions.clone(),
            },
            changes,
        })?;
        image.publish_durable();
        self.bindings.publish(image.sequenced());
        *resources.worlds = Worlds::default();
        let events = match call.input {
            Input::Client(request) => std::slice::from_ref(request),
            _ => &[][..],
        };
        let mut report = report;
        if events.is_empty() {
            report.outcomes.clear();
        }
        self.bindings.release(resources, events, report)
    }

    /// Starts one stock queue for browser events, demand and connector replies.
    pub async fn start_effect_admission(
        self,
        mut config: crate::queue::SpaceConfig,
        registry: Registry,
    ) -> HostResult<crate::queue::Space> {
        config.limits.validate()?;
        config.limits.max_batch_events = 1;
        let runtime = tokio::runtime::Handle::try_current()?;
        crate::queue::Space::start(
            config,
            BoundCore {
                core: self,
                registry,
                runtime,
            },
        )
    }

    /// Selects sponsored rules only from views whose first release succeeded.
    pub(crate) fn demanded_effects(&self, registry: &Registry) -> BTreeSet<(PlanHash, RuleId)> {
        let mut result = BTreeSet::new();
        for demand in self
            .bindings
            .peers
            .values()
            .flat_map(|peer| peer.demand.values())
        {
            let hash = demand.subscription.plan;
            let verified = self.assets.entries[&hash].installed.verified();
            let plan = verified.executable();
            for (&id, rule) in &plan.rules {
                let RuleTrigger::Demand { view } = rule.trigger else {
                    continue;
                };
                if !demand.mounted.contains(&view)
                    || !plan.queries[&rule.query].parameters.is_empty()
                    || !matches!(rule.principal, RulePrincipal::InstalledBy)
                {
                    continue;
                }
                let effects = &plan.handlers[&rule.handler].effects.effects;
                if !effects.is_empty()
                    && effects.iter().all(|&id| {
                        let effect = &plan.effects[&id];
                        effect.repeatable
                            && registry
                                .binding(hash, id, &effect.sink)
                                .is_some_and(|(s, b)| s.repeatable && b.demand_installer.is_some())
                    })
                {
                    result.insert((hash, id));
                }
            }
        }
        result
    }

    /// Selects the single installer paying for every destination of the rule.
    pub(crate) fn demand_target(
        &self,
        registry: &Registry,
        hash: PlanHash,
        id: RuleId,
    ) -> HostResult<(PrincipalId, Target)> {
        let verified = self.assets.entries[&hash].installed.verified();
        let plan = verified.executable();
        let rule = &plan.rules[&id];
        let mut installer = None;
        for &effect in &plan.handlers[&rule.handler].effects.effects {
            let (_, binding) = registry
                .binding(hash, effect, &plan.effects[&effect].sink)
                .ok_or("Unbound demand")?;
            let sponsor = binding.demand_installer.ok_or("Missing demand installer")?;
            if installer
                .replace(sponsor)
                .is_some_and(|prior| prior != sponsor)
            {
                return Err("Ambiguous demand installer".into());
            }
        }
        Ok((
            installer.ok_or("Missing demand installer")?,
            Target {
                instance: self.bindings.installations[&plan.header.lineage].owner,
                handler: rule.handler.0,
                owning_row: None,
            },
        ))
    }

    pub(crate) fn activate_demand(
        &mut self,
        resources: SpaceResources,
        registry: &Registry,
        hash: PlanHash,
        id: RuleId,
        entry: commonfabric_core_store::events::AdmittedEvent,
        now: i64,
    ) -> HostResult<BatchDelivery> {
        let verified = self.assets.entries[&hash].installed.verified();
        let rule = &verified.executable().rules[&id];
        let fuel = rule.budget.fuel;
        let target = entry.target();
        let actor = ActingSession {
            id: SessionId(0),
            principal: entry.principal(),
        };
        let mut seed = [0; 32];
        getrandom::fill(&mut seed)?;
        self.commit_effect(
            resources,
            entry.queue(hash.0, vec![], None, now, seed),
            Invocation {
                actor,
                target,
                input: Input::Demand(id),
                registry,
                fuel,
            },
        )
    }

    /// Consumes a durable response under its original principal and ingress.
    /// Only that pending internal event may invoke the private receiver.
    pub(crate) fn receive_effect(
        &mut self,
        dispatcher: &mut OutboxDispatcher,
        registry: &Registry,
        sequencing: &mut commonfabric_core_store::sequencer::SequencerState,
        now: i64,
    ) -> HostResult<Option<BatchDelivery>> {
        let outbox = dispatcher.outbox();
        let pending = outbox.store().reader()?.read(pending_internal)?;
        for pending in pending {
            let event = pending.event;
            let Some(response) = outbox.response_for_ingress(event.ingress())? else {
                continue;
            };
            let request = outbox
                .request(response.request_id)?
                .ok_or("Missing outbox request")?;
            let target = event.target();
            if request.principal != event.principal()
                || target.instance != request.binding.instance
                || target.handler != request.binding.handler
                || target.owning_row != request.binding.owning_row
                || pending.causing_batch != Some(request.batch)
            {
                return Err("Mismatched outbox response".into());
            }
            let origin = outbox
                .store()
                .reader()?
                .read(|s| {
                    commonfabric_core_store::log::read_batch(
                        s,
                        s.image_positions()?.generation,
                        request.batch,
                    )
                })?
                .ok_or("Missing originating batch")?;
            let [source] = origin.events.as_slice() else {
                return Err("Ambiguous originating event".into());
            };
            if !source.outcome.applied() || source.principal != request.principal.0 {
                return Err("Invalid originating event".into());
            }
            let (hash, _) = self
                .assets
                .installed_plans()
                .find(|(hash, asset)| {
                    let verified = asset.installed.verified();
                    let plan = verified.executable();
                    hash.0 == source.plan_hash
                        && self.bindings.installations[&plan.header.lineage].owner
                            == target.instance
                        && plan.effects.iter().any(|(&id, e)| {
                            e.receiver.0 == target.handler
                                && registry
                                    .binding(**hash, id, &e.sink)
                                    .is_some_and(|(sink, b)| {
                                        sink.sink_id == request.sink_id
                                            && b.grant == request.binding.grant
                                    })
                        })
                })
                .ok_or("Missing bound receiver")?;
            let mut seed = [0; 32];
            getrandom::fill(&mut seed)?;
            let queued = QueuedEvent {
                ingress: event.ingress(),
                principal: event.principal().0,
                target: target.encode(),
                retry_key: None,
                plan_hash: hash.0,
                arguments: vec![response.argument()?],
                evidence: None,
                admitted_at_ms: now,
                random_seed: seed,
            };
            let actor = ActingSession {
                id: SessionId(0),
                principal: event.principal(),
            };
            let mut labels = LabelStore::open(outbox.store())?;
            let mut sequencer = Sequencer::resume(dispatcher.store_mut(), sequencing);
            let resources = SpaceResources {
                sequencer: &mut sequencer,
                labels: &mut labels,
                admission_work: Default::default(),
                worlds: &mut Worlds::default(),
            };
            let delivery = self.commit_effect(
                resources,
                queued,
                Invocation {
                    actor,
                    target,
                    input: Input::Response(&response),
                    registry,
                    fuel: 1_000_000,
                },
            )?;
            return Ok(Some(delivery));
        }
        Ok(None)
    }
}

struct BoundCore {
    core: ExecSpaceCore,
    registry: Registry,
    runtime: tokio::runtime::Handle,
}

impl SpaceCore for BoundCore {
    fn effects(&mut self) -> Option<(&mut ExecSpaceCore, &Registry, &tokio::runtime::Handle)> {
        Some((&mut self.core, &self.registry, &self.runtime))
    }

    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.core.open(store)
    }
    fn designate(
        &mut self,
        store: &mut Store,
        labels: &LabelStore,
        actor: ActingSession,
        event: &[u8],
        instance: Option<&[u8]>,
    ) -> HostResult<bool> {
        self.core.designate(store, labels, actor, event, instance)
    }
    fn pattern_image(&mut self) -> Option<&mut MemoryImage> {
        self.core.pattern_image()
    }
    fn pattern_committed(&mut self) {
        self.core.pattern_committed()
    }
    fn may_receive_plan(&self, actor: ActingSession, hash: PlanHash) -> bool {
        self.core.may_receive_plan(actor, hash)
    }
    fn prepare_view(
        &mut self,
        store: &mut Store,
        labels: &LabelStore,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<()> {
        self.core.prepare_view(store, labels, actor, request)
    }
    fn event_preparer(&self) -> EventPreparer {
        self.core.bindings.event_preparer()
    }
    fn subscribe(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        self.core.subscribe(read, actor, request)
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        self.core.window(read, actor, request)
    }
    fn unsubscribe(&mut self, read: CoreRead, actor: ActingSession, sub: u32) {
        self.core.unsubscribe(read, actor, sub)
    }
    fn source_changed(&mut self, read: CoreRead, id: SessionId) -> HostResult<BatchDelivery> {
        self.core.source_changed(read, id)
    }
    fn redeliver(
        actor: ActingSession,
        message: &EventMessage,
        outcome: &[u8],
    ) -> HostResult<Outcome> {
        ExecSpaceCore::<BrowserBindings>::redeliver(actor, message, outcome)
    }

    fn batch(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery> {
        let core = &mut self.core;
        core.refresh_installation(resources.sequencer.store())?;
        let [request] = events else {
            return Err("Expected a single event for effect admission".into());
        };
        let event = request.queued();
        let hash = PlanHash(event.plan_hash);
        if request.rule.is_some()
            || !core.bindings.current_event(request, hash)
            || core.assets.entries[&hash]
                .installed
                .verified()
                .session_handler(HandlerId(request.target.handler))
                .is_none_or(|h| h.effects.effects.is_empty())
        {
            return core.batch(resources, events);
        }
        let image = core.image.as_mut().ok_or("Missing image")?;
        core.bindings
            .prepare_events(image, resources.sequencer.store(), events)?;
        if let Some(reason) = core.bindings.rejection(
            image,
            CoreRead {
                sequencer: resources.sequencer,
                labels: resources.labels,
                worlds: resources.worlds,
            },
            request,
        )? {
            return Ok(BatchDelivery {
                outcomes: vec![Outcome::Rejected { reason }],
                ..Default::default()
            });
        }
        let delivery = core.commit_effect(
            resources,
            event,
            Invocation {
                actor: request.session,
                target: request.target,
                input: Input::Client(request),
                registry: &self.registry,
                fuel: request.fuel(),
            },
        )?;
        Ok(delivery)
    }
}
