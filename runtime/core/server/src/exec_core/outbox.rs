//! Admits bound effect sites and consumes their labeled internal responses
//! on the writer that owns the current installation.

use super::*;
use crate::connectors::{OutboxDispatcher, Registry};
use commonfabric_core_exec::{
    Datum,
    outbox::{
        DerivedRequestKey, OutboxCheck, OutboxRequest, OutboxResponse,
        derived::{Site, request_digest},
        idempotency_key,
    },
    runtime::{Destination, WritePolicy},
};
use commonfabric_core_store::{
    events::{EventTarget as Target, pending_internal},
    outbox::ResponseEvent,
};

fn payload_bytes(value: &Value) -> HostResult<Vec<u8>> {
    match value {
        Value::Bytes(bytes) => Ok(bytes.0.clone()),
        Value::Text(text) => Ok(text.index_key().to_vec()),
        _ => Err("Invalid connector payload".into()),
    }
}

/// The compiler links one demand handler, effect and response relation.
/// Keep its keyed row in the same checked overlay as the request.
fn stage_derived(
    verified: &VerifiedPlan,
    context: &RowContext,
    event: &QueuedEvent,
    (site, digest): (Site, [u8; 32]),
    request: &mut OutboxRequest,
    result: &mut EventOverlay,
) -> HostResult<()> {
    let identity = context.host.identity.as_ref().ok_or("Missing mint")?;
    let time = event.admitted_at_ms;
    let key = DerivedRequestKey {
        instance: site.instance,
        call_site: site.call_site,
        digest,
        label_class: request.request_label,
        freshness_bucket: site
            .freshness_interval_ms
            .map_or(0, |v| time as u64 / v.get()),
    };
    let id = key.row_id(identity);
    if context.overlay.get(site.relation, &id)?.is_some()
        || verified.executable().relations[&site.relation.relation].scope != Scope::PerSpace
    {
        return Err("Invalid derived request row".into());
    }
    let request_id = idempotency_key(identity, event.ingress, request.site, request.ordinal);
    let mut row = empty(id, site.instance, 0, &context.host.indexes[&site.relation]);
    row.fields = [
        (0, Stored::Bytes(site.instance.to_vec())),
        (1, Stored::Bytes(site.call_site.0.to_vec())),
        (2, Stored::Bytes(key.digest.to_vec())),
        (3, Stored::Int(key.label_class.into())),
        (4, Stored::Int(key.freshness_bucket as i64)),
        (5, Stored::Bytes(request_id.to_vec())),
        (6, Stored::Int(time)),
        (7, Stored::Bytes(event.principal.to_vec())),
        (8, Stored::Int(0)),
    ]
    .into();
    label_row(&mut row, key.label_class);
    result.upserts.push((site.relation, row));
    request.response_target.owning_row = Some(id);
    Ok(())
}

fn label_row(row: &mut Row, class: u32) {
    row.labels.existence = class;
    row.labels.derived = class;
    row.labels.integrity = class;
    for visibility in row.visibility.values_mut() {
        *visibility = class;
    }
}

impl Edits {
    /// Resolves both labels in the same dictionary used by the VM. The
    /// checked sequencer joins them and binds the grant inside the commit.
    fn requests(
        &mut self,
        registry: &Registry,
        verified: &VerifiedPlan,
        context: &RowContext,
        projection: &world::Projection,
        event: &QueuedEvent,
        result: &mut EventOverlay,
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
                let instance = context.instance;
                let (bytes, derived) = if let Value::Record(fields) = &*payload.value {
                    let site = Site::from_plan(verified, instance, RuleId(id.0), &binding.name)?;
                    let field = |n| fields.get(&n).ok_or("Missing derived request field");
                    let bytes = payload_bytes(&field(0)?.value)?;
                    let digest = request_digest(sink.sink_id, &[], &bytes);
                    let interval = site.freshness_interval_ms.map_or(0, NonZeroU64::get);
                    if fields.len() != 3
                        || !matches!(&*field(1)?.value, Value::Bytes(v) if v.0 == digest)
                        || !matches!(*field(2)?.value, Value::Int(v) if v >= 0 && v as u64 == interval)
                        || site.target().encode() != event.target
                        || binding.site != site.call_site
                        || binding.demand_installer != Some(context.actor.principal)
                        || !sink.repeatable
                        || fields.values().any(|v| v.label != projection.dictionary.public())
                        || payload.label != projection.dictionary.public()
                        || entry.label != projection.dictionary.public()
                    {
                        return Err("Invalid derived request".into());
                    }
                    (bytes, Some((site, digest)))
                } else {
                    (payload_bytes(&payload.value)?, None)
                };
                let mut request = OutboxRequest {
                    sink_id: sink.sink_id,
                    site: binding.site,
                    ordinal: *ordinal,
                    payload_bytes: bytes,
                    request_label: class(&payload.label)?,
                    branch_label: class(&entry.label)?,
                    grant: binding.grant,
                    expires_at_ms: event.admitted_at_ms
                        .checked_add(binding.lifetime.as_millis().try_into()?)
                        .ok_or("Invalid request expiry")?,
                    response_target: Target {
                        instance,
                        handler: effect.receiver.0,
                        owning_row: None,
                    },
                };
                if let Some(derived) = derived {
                    stage_derived(verified, context, event, derived, &mut request, result)?;
                }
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
    Response(&'a ResponseEvent, EffectId),
    Demand(&'a Activation),
}

/// One admitted subscription provides caller arguments and the viewer.
/// The installer remains the principal of the durable rule event.
pub(crate) struct Activation {
    hash: PlanHash,
    id: RuleId,
    pub installer: PrincipalId,
    pub target: Target,
    actor: ActingSession,
    sub: u32,
}

/// Every destination must authorize demand under the same installer.
fn sponsor(verified: &VerifiedPlan, rule: &RuleDef, registry: &Registry) -> Option<PrincipalId> {
    let plan = verified.executable();
    let mut installer = None;
    for &effect in &plan.handlers[&rule.handler].effects.effects {
        let def = &plan.effects[&effect];
        let (sink, binding) = registry.binding(verified.hash(), effect, &def.sink)?;
        let principal = binding.demand_installer?;
        if !def.repeatable || !sink.repeatable || installer.is_some_and(|old| old != principal) {
            return None;
        }
        installer = Some(principal);
    }
    installer
}

impl Activation {
    fn argument(
        &self,
        verified: &VerifiedPlan,
        context: &RowContext,
        projection: &mut world::Projection,
        time: i64,
        fuel: &mut u64,
    ) -> HostResult<Datum> {
        let plan = verified.executable();
        let host = context.host;
        let rule = &plan.rules[&self.id];
        let peer = host.peers.get(&self.actor.id).ok_or("Missing viewer")?;
        let demand = peer.demand.get(&self.sub).ok_or("Missing demand")?;
        let policy = host.policy(context.instance, plan, context.labels, self.actor, time)?;
        let mut worlds = Worlds::default();
        let source = &mut *worlds.project(
            verified,
            host.viewer(
                self.actor,
                policy.instance,
                columns::Source::Overlay(context.overlay),
            ),
            &policy,
            context.labels,
            host.root.as_ref().ok_or("Missing image")?,
            Some(context.overlay),
        )?;
        let homes = host.roots.attach(self.actor, plan, &mut source.world);
        let dictionary = &mut source.dictionary;
        let (session, _) = checked(policy.session(&peer.session, 0, dictionary))?;
        homes.bind(
            verified,
            &mut source.world,
            &session,
            host.identity.as_ref().ok_or("Missing mint")?,
            dictionary,
        )?;
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            verified,
            &source.world,
            &session,
            host.identity.as_ref().ok_or("Missing mint")?,
            &bindings,
            &authority,
        );
        let params = demand
            .subscription
            .params
            .iter()
            .take(
                plan.queries[&rule.query]
                    .parameters
                    .iter()
                    .filter(|p| p.source == ParameterSource::Caller)
                    .count(),
            )
            .map(|v| commonfabric_core_exec::eval::constant_datum(v, &dictionary.public()))
            .collect::<Vec<_>>();
        let mut counters = Default::default();
        let output =
            checked(evaluator.query(rule.query, &params, dictionary, *fuel, &mut counters))?;
        *fuel = fuel.saturating_sub(counters.fuel_used);
        let [row] = output.rows.as_slice() else {
            return Err("Expected one demand row".into());
        };
        if output.existence != dictionary.public() || row.record.label != dictionary.public() {
            return Err("Withheld demand".into());
        }
        checked(transfer(
            &row.record,
            dictionary,
            &mut projection.dictionary,
        ))
    }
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
                    observation: None,
                    event: event.retry_key.clone(),
                    request: None,
                    generation: root.positions().generation,
                    disposition,
                }),
                applied,
            })
        };
        let required =
            crate::describe::verb_role(plan, HandlerId(self.target.handler)).max(Role::Writer);
        if role(self.actor.principal, &host.roots.roles).is_none_or(|r| r < required) {
            return Ok((decision(refused(ReasonClass::Policy), false), vec![]));
        }
        if let (Input::Response(response, effect), Some(id)) = (&self.input, self.target.owning_row)
        {
            let (_, binding) = self
                .registry
                .binding(verified.hash(), *effect, &plan.effects[effect].sink)
                .ok_or("Missing derived binding")?;
            let site = Site::from_plan(
                verified,
                self.target.instance,
                RuleId(effect.0),
                &binding.name,
            )?;
            let relation = site.relation;
            let mut row = overlay
                .get(relation, &id)?
                .ok_or("Missing pending request")?;
            if site.call_site != binding.site
                || row.owner != self.target.instance
                || row.fields.get(&5) != Some(&Stored::Bytes(response.request_id.to_vec()))
                || row.fields.get(&8) != Some(&Stored::Int(0))
            {
                return Err("Mismatched derived response".into());
            }
            label_row(&mut row, response.label);
            let state = if let OutboxResponse::Ok(bytes) = &response.response {
                row.fields.insert(10, Stored::Bytes(bytes.clone()));
                1
            } else {
                2
            };
            row.fields.insert(8, Stored::Int(state));
            row.fields.insert(9, Stored::Int(event.admitted_at_ms));
            let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
            result.upserts.push((relation, row));
            return Ok((result, vec![]));
        }
        let policy = host.policy(
            self.target.instance,
            plan,
            labels,
            self.actor,
            event.admitted_at_ms,
        )?;
        let mut worlds = Worlds::default();
        let projection = &mut *worlds.project(
            verified,
            host.viewer(
                self.actor,
                policy.instance,
                columns::Source::Overlay(overlay),
            ),
            &policy,
            labels,
            root,
            Some(overlay),
        )?;
        let context = RowContext {
            instance: self.target.instance,
            host,
            actor: self.actor,
            labels,
            overlay,
        };
        let mut fuel = self.fuel;
        let internal = match self.input {
            Input::Demand(demand) => {
                let Ok(argument) = demand.argument(
                    verified,
                    &context,
                    projection,
                    event.admitted_at_ms,
                    &mut fuel,
                ) else {
                    return Ok((decision(refused(ReasonClass::Invalid), false), vec![]));
                };
                Some(argument)
            }
            Input::Response(response, _) => Some(response_input(response, projection, labels)?),
            _ => None,
        };
        let dictionary = &mut projection.dictionary;
        let world = &mut projection.world;
        let homes = host.roots.attach(self.actor, plan, world);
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
        let home_inputs = homes.bind(
            verified,
            world,
            &session,
            host.identity.as_ref().ok_or("Missing mint")?,
            dictionary,
        )?;
        let bindings = Default::default();
        let authority = Default::default();
        let mut evaluator = Evaluator::new(
            verified,
            world,
            &session,
            host.identity.as_ref().ok_or("Missing mint")?,
            &bindings,
            &authority,
        );
        if matches!(self.input, Input::Client(_)) {
            evaluator.origin = EventOrigin::Session;
        }
        let handler = HandlerId(self.target.handler);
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
                let Some(argument) = commonfabric_core_abi::event_arguments(
                    &message.arguments,
                    &dictionary.public(),
                )
                .filter(crate::resolve::valid_principals) else {
                    return Ok((decision(refused(ReasonClass::Invalid), false), vec![]));
                };
                argument
            }
            Input::Response(..) | Input::Demand(_) => internal.unwrap(),
        };
        let mut args = vec![argument];
        for &input in plan.handlers[&handler].state.values() {
            let value = match home_inputs.get(&input) {
                Some(value) => Ok(value.clone()),
                None => evaluator.input(input, dictionary),
            };
            let missing = match &value {
                Ok(value) => matches!(*value.value, Value::Reason(_)),
                Err(_) => true,
            };
            if missing && let Some(refusal) = evaluator.wish_refusal(input) {
                return Ok((decision(refusal, false), vec![]));
            }
            args.push(checked(value)?);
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
        let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let Ok(requests) = edits.requests(
            self.registry,
            verified,
            &context,
            projection,
            event,
            &mut result,
        ) else {
            return Ok((decision(refused(ReasonClass::Policy), false), vec![]));
        };
        if let Input::Demand(demand) = self.input
            && requests.len() > plan.rules[&demand.id].budget.effects as usize
        {
            return Ok((decision(refused(ReasonClass::Budget), false), vec![]));
        }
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
        if self
            .bindings
            .installations
            .get(&call.target.instance)
            .is_none_or(|s| s.lineage != plan.header.lineage)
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
            self.bindings.installations[&call.target.instance]
                .inputs
                .values()
                .map(|v| v.relation),
        );
        let mut queries = summary.reads.queries.clone();
        if let Input::Demand(demand) = call.input {
            queries.insert(plan.rules[&demand.id].query);
        }
        for query in queries {
            required.extend(demand::collections(
                plan,
                plan.queries[&query].inputs.iter().cloned(),
            ));
        }
        world::promote(
            &self.bindings.publication.dependencies,
            image,
            seq.store(),
            plan,
            required,
        )?;
        self.bindings.publish(image.sequenced());
        let check = OutboxCheck {
            sinks: call.registry.specs(),
            subject: did,
        };
        let mut prepare = text::root_writes(seq.store(), &self.assets, self.bindings.text_sites())?;
        let mut options = BatchOptions {
            coarse_time_ms: event.admitted_at_ms,
            ..Default::default()
        };
        if prepare.0.iter().any(|sites| !sites.is_empty()) {
            options.derive = Some(&mut prepare);
        }
        let report = check.submit(seq, vec![event], options, |event, overlay| {
            call.run(&self.bindings, &verified, resources.labels, event, overlay)
                .map_err(|e| {
                    e.downcast::<binding::Error>()
                        .map(|e| *e)
                        .unwrap_or(binding::Error::Format("Cannot stage effect"))
                })
        })?;
        engine::install_report(image, seq, &report)?;
        self.bindings.stage_release(image.sequenced());
        resources
            .worlds
            .mark_changed(report.changed.iter().copied());
        resources.worlds.committed(&report);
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

    pub(crate) fn publish_effect(
        &mut self,
        report: &BatchReport,
        changes: Vec<image::RowChange>,
    ) -> HostResult<()> {
        let image = self.image.as_mut().ok_or("Missing image")?;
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
        Ok(())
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

    /// Retains a fixed-size identity for the exact ABI arguments that passed release.
    pub(crate) fn subscribe_effects(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        let sub = request.sub_id;
        let digest = commonfabric_core_ir::bundle::content_hash(&request.parameters);
        let reply = self.subscribe(read, actor, request)?;
        if matches!(reply, ViewReply::Delivery(_)) {
            self.bindings
                .peers
                .get_mut(&actor.id)
                .and_then(|p| p.demand.get_mut(&sub))
                .ok_or("Missing released subscription")?
                .caller_digest = Some(digest);
        }
        Ok(reply)
    }

    /// Coalesces identical live demands. Parameterless rules retain their
    /// original retry key across upgrades and process restarts.
    pub(crate) fn demanded_effects(
        &self,
        registry: &Registry,
        now: i64,
    ) -> BTreeMap<Vec<u8>, Activation> {
        let mut result = BTreeMap::new();
        for peer in self.bindings.peers.values() {
            for (&sub, demand) in &peer.demand {
                let hash = demand.subscription.plan;
                let verified = self.assets.entries[&hash].installed.verified();
                let plan = verified.executable();
                for (&id, rule) in &plan.rules {
                    let RuleTrigger::Demand { view } = rule.trigger else {
                        continue;
                    };
                    let query = &plan.queries[&rule.query];
                    let callers = query
                        .parameters
                        .iter()
                        .filter(|p| p.source == ParameterSource::Caller)
                        .count();
                    if !demand.mounted.contains(&view)
                        || (callers != 0 && callers != demand.subscription.params.len())
                        || !matches!(rule.principal, RulePrincipal::InstalledBy)
                    {
                        continue;
                    }
                    let Some(installer) = sponsor(&verified, rule, registry) else {
                        continue;
                    };
                    let Ok(instance) =
                        <[u8; 32]>::try_from(demand.subscription.instance.as_slice())
                    else {
                        continue;
                    };
                    let mut key = b"rule\0demand".to_vec();
                    key.extend(hash.0);
                    if self.bindings.installations[&instance]
                        .selection
                        .directory
                        .is_some()
                    {
                        key.extend(instance);
                    }
                    key.extend(id.0.to_be_bytes());
                    if callers > 0 {
                        let Some(digest) = demand.caller_digest else {
                            continue;
                        };
                        key.extend(digest);
                    }
                    if query.viewer_dependent
                        || query
                            .parameters
                            .iter()
                            .any(|p| p.source != ParameterSource::Caller)
                    {
                        key.extend(peer.actor.principal.0);
                    }
                    if let Some(binding) = plan
                        .effects
                        .get(&EffectId(id.0))
                        .and_then(|e| registry.binding(hash, EffectId(id.0), &e.sink))
                        && let Ok(site) = Site::from_plan(&verified, instance, id, &binding.1.name)
                        && let Some(interval) = site.freshness_interval_ms
                    {
                        key.extend((now as u64 / interval.get()).to_be_bytes());
                    }
                    result.entry(key).or_insert(Activation {
                        hash,
                        id,
                        actor: peer.actor,
                        sub,
                        installer,
                        target: Target {
                            instance,
                            handler: rule.handler.0,
                            owning_row: None,
                        },
                    });
                }
            }
        }
        result
    }

    pub(crate) fn activate_demand(
        &mut self,
        resources: SpaceResources,
        registry: &Registry,
        demand: &Activation,
        entry: commonfabric_core_store::events::AdmittedEvent,
        now: i64,
    ) -> HostResult<BatchDelivery> {
        let verified = self.assets.entries[&demand.hash].installed.verified();
        let rule = &verified.executable().rules[&demand.id];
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
            entry.queue(demand.hash.0, vec![], None, now, seed),
            Invocation {
                actor,
                target,
                input: Input::Demand(demand),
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
            let hash = PlanHash(source.plan_hash);
            let verified = self
                .assets
                .installed_plan(hash)
                .ok_or("Missing originating plan")?
                .installed
                .verified();
            let plan = verified.executable();
            let effect = plan
                .effects
                .iter()
                .find_map(|(&id, e)| {
                    let (sink, binding) = registry.binding(hash, id, &e.sink)?;
                    (e.receiver.0 == target.handler
                        && sink.sink_id == request.sink_id
                        && binding.grant == request.binding.grant)
                        .then_some(id)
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
                    input: Input::Response(&response, effect),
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
    fn resync_withdrawn(
        &mut self,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> Option<FirstMessage> {
        self.core.resync_withdrawn(actor, request)
    }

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
    fn refresh_indexes(&mut self, store: &mut Store, worlds: &mut Worlds) -> HostResult<()> {
        self.core.refresh_indexes(store, worlds)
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
        self.core.subscribe_effects(read, actor, request)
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
