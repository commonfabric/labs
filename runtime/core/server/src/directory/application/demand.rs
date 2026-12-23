//! Compiled demand uses the subscriber's query context and the installer's
//! durable send authority. The request row owns coalescing across restarts.

use super::{BrowserPolicy, Execution, InstancePlan, Live, Peer, ProviderExpiry, Subscription};
use crate::{
    HostResult, auth::did, connectors::Registry, directory::CreationPolicy, lifecycle::now,
    protocol::ReasonClass, queue::journal,
};
use commonfabric_core_exec::{
    Datum, Value,
    across::transfer,
    demand::Consumer,
    eval::{Evaluator, constant_datum},
    outbox::{
        DerivedRequestKey, DerivedRequests, OutboxCheck, PayerConfig,
        derived::{Binding, Demand, Site, request_digest},
        native,
    },
    space_instance::{PrincipalId, SpaceInstance},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::{
    binding::Store,
    events::{Admission, AdmissionConfig, EventAdmission},
    outbox::Outbox,
};
use std::num::NonZeroU64;

pub(in crate::directory) struct Activation {
    pub(super) id: RuleId,
    pub(super) site: Site,
    installed: InstancePlan,
    parameters: Vec<Literal>,
    installer: PrincipalId,
    binding: Binding,
    time: i64,
}

/// Binds the compiler's linked effect, receiver and relation together.
pub(super) fn resolve(
    installed: &InstancePlan,
    instance: [u8; 32],
    id: RuleId,
    registry: &Registry,
    time: i64,
) -> Option<(Site, PrincipalId, Binding)> {
    let verified = commonfabric_core_verify::verify_plan(&installed.plan).ok()?;
    resolve_site(&verified, instance, id, registry, time)
}

fn resolve_site(
    verified: &commonfabric_core_exec::VerifiedPlan,
    instance: [u8; 32],
    id: RuleId,
    registry: &Registry,
    time: i64,
) -> Option<(Site, PrincipalId, Binding)> {
    let plan = verified.executable();
    let rule = plan.rules.get(&id)?;
    let effect = EffectId(id.0);
    let def = plan.effects.get(&effect)?;
    let (sink, binding) = registry.binding(verified.hash(), effect, &def.sink)?;
    let installer = binding.demand_installer?;
    let site = Site::from_plan(verified, instance, id, &binding.name).ok()?;
    if !matches!(rule.principal, RulePrincipal::InstalledBy)
        || !sink.repeatable
        || site.call_site != binding.site
        || plan.relations[&site.relation.relation].scope != Scope::PerSpace
    {
        return None;
    }
    Some((
        site,
        installer,
        Binding {
            sink_id: sink.sink_id,
            parameters: vec![],
            allow_demand: true,
            payer: Some(PayerConfig::Installer(installer)),
            grant: binding.grant,
            expires_at_ms: time.checked_add(binding.lifetime.as_millis().try_into().ok()?)?,
            debounce_ms: 0,
            max_requests: rule.budget.effects,
            charge_per_request: 0,
            charge_limit: 0,
            interval_ms: NonZeroU64::MIN,
        },
    ))
}

impl Subscription {
    /// An internal request view is available only at a configured demand
    /// site. The compiler projects the caller tuple without reading state.
    pub(super) fn sponsor(
        &self,
        live: &Live,
        installed: &InstancePlan,
        time: i64,
    ) -> Option<(RuleId, Site, PrincipalId, Binding)> {
        let (&id, _) = installed.plan.rules.iter().find(|(_, r)| {
            matches!(r.trigger, RuleTrigger::Demand { view } if view == self.window.slot)
                && installed.plan.queries[&r.query].inputs.is_empty()
        })?;
        let (site, installer, binding) = resolve(
            installed,
            self.instance(),
            id,
            &live.application.effects,
            time,
        )?;
        live.core
            .role(installer)?
            .can_write()
            .then_some((id, site, installer, binding))
    }

    pub(in crate::directory) fn activation(
        &self,
        live: &Live,
        peer: &Peer,
        parameters: &[u8],
    ) -> Option<Vec<Activation>> {
        Self::activation_for(
            live,
            self.instance(),
            self.window.slot,
            commonfabric_core_abi::view_parameters(parameters)?,
            &self.missing_requests,
            || self.current(live, peer, None),
        )
    }

    fn activation_for(
        live: &Live,
        instance: [u8; 32],
        slot: ViewId,
        parameters: Vec<Literal>,
        missing: &[RuleId],
        current: impl Fn() -> Option<InstancePlan>,
    ) -> Option<Vec<Activation>> {
        let installed = current()?;
        let time = (now() / 1000 * 1000) as i64;
        let mut calls = vec![];
        for (&id, rule) in &installed.plan.rules {
            let RuleTrigger::Demand { view } = rule.trigger else {
                continue;
            };
            let direct = view == slot && installed.plan.queries[&rule.query].inputs.is_empty();
            if !direct && !missing.contains(&id) {
                continue;
            }
            let Some((site, installer, binding)) =
                resolve(&installed, instance, id, &live.application.effects, time)
            else {
                continue;
            };
            if !live.core.role(installer).is_some_and(|r| r.can_write()) {
                continue;
            }
            calls.push(Activation {
                id,
                site,
                installed: current()?,
                parameters: if direct { parameters.clone() } else { vec![] },
                installer,
                binding,
                time,
            });
        }
        (!calls.is_empty()).then_some(calls)
    }
}

fn budget_interval_ms(budget: &RuleBudget) -> u64 {
    budget.interval_seconds.saturating_mul(1000).max(1)
}

// Each live activation opens a fresh dispatcher. Recover the label class's
// interval count from its durable request headers, including pending rows.
// A joined hit still takes precedence over a refusal for a new request.
fn at_limit(
    world: &commonfabric_core_exec::World,
    site: &Site,
    budget: &RuleBudget,
    class: u32,
    time: i64,
) -> bool {
    let limit = budget.effects as usize;
    let interval = budget_interval_ms(budget);
    let current = |row: &commonfabric_core_exec::Row| {
        let field = |n| row.fields.get(&FieldId(n)).map(|v| &*v.value);
        let Some(Value::Int(start)) = field(6) else {
            return false;
        };
        *start >= 0
            && *start as u64 / interval == time as u64 / interval
            && matches!(field(0), Some(Value::Bytes(id)) if id.0 == site.instance)
            && matches!(field(1), Some(Value::Bytes(id)) if id.0 == site.call_site.0)
            && matches!(field(3), Some(Value::Int(c)) if *c == i64::from(class))
    };
    world
        .rows
        .iter()
        .filter(|(key, row)| key.relation == site.relation.relation && current(row))
        .take(limit)
        .count()
        == limit
}

// Scalar bindings acquire their field addresses from the installed interface.
fn session_binding(plan: &ExecutablePlan, policy: &BrowserPolicy, query: QueryId) -> bool {
    plan.queries[&query].inputs.iter().any(|input| {
        matches!(input, ViewInput::Binding { input }
            if policy.inputs.get(input).is_some_and(|field|
                plan.relations[&field.relation].scope == Scope::PerSession ||
                plan.interface.field_scopes.get(field) == Some(&Scope::PerSession)))
    })
}

/// The viewer and the dispatch principal each need read authority. The
/// configured payer contributes no evidence to either clearance.
fn request_class(
    classes: &commonfabric_core_store::labels::LabelStore,
    labels: &LabelDictionary,
    label: &commonfabric_core_kernel::TimedLabel,
    viewer: &commonfabric_core_exec::cfc::Session,
    installer: PrincipalId,
    sink: &commonfabric_core_exec::outbox::SinkSpec,
    time: u64,
) -> Option<u32> {
    let shape = labels.resolve(label).ok()?;
    if !viewer.clearance().allows(shape)
        || !crate::describe::clearance_at(installer, classes, time).allows(shape)
        || !sink.fits(&super::bindings::portable(shape)?)
    {
        return None;
    }
    // A new join has no cached response. Dispatch reserves its number
    // under the directory lock before writing the first request.
    classes
        .find_class(shape)
        .or_else(|| classes.next_class(0).ok())
}

impl Activation {
    /// Checks the entire request before transferring it to the dispatch handler.
    pub(super) fn argument(
        &self,
        execution: &Execution,
        peer: &Peer,
        labels: &mut LabelDictionary,
        fuel: &mut u64,
    ) -> Result<Datum, ReasonClass> {
        let verified = commonfabric_core_verify::verify_plan(&self.installed.plan)
            .map_err(|_| ReasonClass::Invalid)?;
        let mut viewer = execution
            .project_for(
                peer.session.principal,
                Some(peer),
                self.site.instance,
                &self.installed,
                false,
            )
            .ok_or(ReasonClass::Policy)?;
        let (session, _) = viewer.policy.session(&viewer.session, 0, &viewer.labels)?;
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified,
            &viewer.world,
            &session,
            &execution.application.identity,
            &bindings,
            &authority,
        );
        let rule = &self.installed.plan.rules[&self.id];
        if session_binding(&self.installed.plan, &viewer.policy, rule.query) {
            return Err(ReasonClass::Policy);
        }
        let params = self
            .parameters
            .iter()
            .map(|v| constant_datum(v, &viewer.labels.public()))
            .collect::<Vec<_>>();
        let mut work = Default::default();
        let result = eval.query(rule.query, &params, &mut viewer.labels, *fuel, &mut work)?;
        *fuel = fuel.saturating_sub(work.fuel_used);
        let [row] = result.rows.as_slice() else {
            return Err(ReasonClass::Invalid);
        };
        let mut record = row.record.clone();
        let disclosure =
            native::disclosure(&record, &mut viewer.labels).ok_or(ReasonClass::Policy)?;
        record.label = viewer
            .labels
            .join_ids(&result.existence, &disclosure)
            .map_err(|_| ReasonClass::Policy)?;
        if native::input(&self.installed.plan, self.id).is_some() {
            if record.label != viewer.labels.public()
                && !native::Request::is_generation(
                    row.field(FieldId(0)).map_err(|_| ReasonClass::Invalid)?,
                )
            {
                return Err(ReasonClass::Policy);
            }
            let sink = execution
                .application
                .effects
                .specs()
                .get(&self.binding.sink_id)
                .ok_or(ReasonClass::Policy)?;
            let class = request_class(
                &viewer.classes,
                &viewer.labels,
                &record.label,
                &session,
                self.installer,
                sink,
                viewer.policy.time,
            )
            .ok_or(ReasonClass::Policy)?;
            if at_limit(&viewer.world, &self.site, &rule.budget, class, self.time) {
                return Err(ReasonClass::Budget);
            }
        } else if record.label != viewer.labels.public() {
            return Err(ReasonClass::Policy);
        }
        Ok(transfer(&record, &viewer.labels, labels)?)
    }

    /// Checks the request tuple against the bound sink and freshness.
    pub(super) fn payload(
        &self,
        payload: &Datum,
        labels: &LabelDictionary,
    ) -> Result<Vec<u8>, ReasonClass> {
        let Value::Record(fields) = &*payload.value else {
            return Err(ReasonClass::Invalid);
        };
        let field = |i| {
            fields
                .get(&i)
                .map(|d| &*d.value)
                .ok_or(ReasonClass::Invalid)
        };
        if fields.len() == 2 && native::input(&self.installed.plan, self.id).is_some() {
            let interval = self.site.freshness_interval_ms.map_or(0, NonZeroU64::get);
            if !matches!(field(1)?,Value::Int(v) if *v>=0 && *v as u64==interval) {
                return Err(ReasonClass::Policy);
            }
            let data = fields.get(&0).ok_or(ReasonClass::Invalid)?;
            if payload.label != labels.public() {
                return native::Request::generation(data).ok_or(ReasonClass::Policy);
            }
            return native::Request::public(data, labels, true).ok_or(ReasonClass::Policy);
        }
        let bytes = match field(0)? {
            Value::Text(v) => v.index_key().to_vec(),
            Value::Bytes(v) => v.0.clone(),
            _ => return Err(ReasonClass::Invalid),
        };
        let digest = request_digest(self.binding.sink_id, &[], &bytes);
        let interval = self.site.freshness_interval_ms.map_or(0, NonZeroU64::get);
        if fields.len() != 3
            || payload.label != labels.public()
            || fields.values().any(|v| v.label != labels.public())
            || !matches!(field(1)?, Value::Bytes(v) if v.0 == digest)
            || !matches!(field(2)?, Value::Int(v) if *v >= 0 && *v as u64 == interval)
        {
            return Err(ReasonClass::Policy);
        }
        Ok(bytes)
    }
}

pub(super) fn outbox(store: Store) -> HostResult<Outbox> {
    let (bound, append) = journal(&store)?;
    Ok(Outbox::open(EventAdmission::open(
        store,
        AdmissionConfig::default(),
        bound,
        append,
    )?)?)
}

impl Live {
    /// Recheck the live consumer at dispatch. A later release may have
    /// replaced the request, closed the subscription, or revoked access.
    pub(super) fn activate_missing(mut self, settings: &CreationPolicy) -> HostResult<Self> {
        for (id, sub) in std::mem::take(&mut self.application.refresh_demand) {
            if let Some((peer, request, missing)) = self
                .engine
                .as_ref()
                .and_then(|e| e.missing_requests(id, sub))
            {
                let instance = request.instance.as_slice().try_into()?;
                if peer.accepts_demand()
                    && peer.read_access(&self).is_some_and(|r| r.can_read())
                    && let Some(mut calls) = Subscription::activation_for(
                        &self,
                        instance,
                        request.view,
                        request.params,
                        &missing,
                        || {
                            self.instance_plan(&peer, instance, None)
                                .filter(|p| p.hash == request.plan)
                        },
                    )
                {
                    calls.retain(|call| missing.contains(&call.id));
                    self = self.activate(&peer, sub, calls, settings)?;
                }
                continue;
            }
            let Some(subscriber) = self.subscribers.get(&id) else {
                continue;
            };
            let Some(peer) = subscriber.peer.upgrade().filter(|p| p.accepts_demand()) else {
                continue;
            };
            let Some(demand) = subscriber.demands.get(&sub).filter(|d| d.branch.is_none()) else {
                continue;
            };
            let Some(read) = demand
                .application
                .as_ref()
                .filter(|r| !r.missing_requests.is_empty())
            else {
                continue;
            };
            if let Some(mut calls) = read.activation(&self, &peer, &demand.parameters) {
                calls.retain(|call| read.missing_requests.contains(&call.id));
                self = self.activate(&peer, sub, calls, settings)?;
            }
        }
        Ok(self)
    }

    pub(in crate::directory) fn activate(
        mut self,
        peer: &Peer,
        sub: u32,
        calls: Vec<Activation>,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        for call in calls {
            if !peer.accepts_demand() {
                break;
            }
            self = self.activate_one(peer, sub, call, settings)?;
        }
        Ok(self)
    }

    fn activate_one(
        mut self,
        peer: &Peer,
        sub: u32,
        call: Activation,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let target = call.site.target();
        let time = call.time;
        self = self.with_ingress()?;
        let Some(Admission::New(entry)) =
            self.application
                .reserved()?
                .admit(call.installer, target, None, time, time)?
        else {
            return Err("Missing demand ingress".into());
        };
        let mut seed = [0; 32];
        getrandom::fill(&mut seed)?;
        let queued = entry.queue(call.installed.hash.0, vec![], None, time, seed);
        let prepared = self.execution().run(
            super::event::Input::Demand(peer, &call),
            &call.installed,
            target.instance,
            HandlerId(target.handler),
            &queued,
            &self.application.effects,
        );
        let mut store = self.core.into_store()?;
        let mut changed = false;
        if let Ok((overlay, requests, effects)) = prepared
            && overlay.commit_decision.applied()
            && overlay.upserts.is_empty()
            && overlay.deletes.is_empty()
            && let [request] = requests.as_slice()
            && peer.accepts_demand()
        {
            let key = DerivedRequestKey {
                instance: target.instance,
                call_site: call.site.call_site,
                digest: request_digest(call.binding.sink_id, &[], &request.payload_bytes),
                label_class: request.request_label,
                freshness_bucket: call
                    .site
                    .freshness_interval_ms
                    .map_or(0, |n| time as u64 / n.get()),
            };
            let row = key.row_id(&self.application.identity);
            if self
                .reader
                .borrow_mut()
                .read(|s| s.get(call.site.relation, &row))?
                .is_none()
            {
                super::event::record_classes(&mut store, &effects.staged_labels)?;
                let mut requests = DerivedRequests::new(call.site, call.binding);
                requests.demand(
                    Demand {
                        consumer: Consumer::Subscription {
                            session: u64::from_le_bytes(peer.id[..8].try_into()?),
                            id: sub.into(),
                        },
                        row,
                    },
                    peer.session.principal,
                    request.request_label,
                    request.payload_bytes.clone(),
                    time as u64,
                );
                let mut outbox = outbox(store)?;
                let check = OutboxCheck {
                    sinks: self.application.effects.specs(),
                    subject: did,
                };
                if peer.accepts_demand() {
                    let report = requests.fire(&mut outbox, &check, queued)?;
                    self.application.pending |= !report.outbox.is_empty();
                    changed = !report.changed.is_empty();
                    store = Self::install_batch(
                        &mut self.engine,
                        &mut self.application,
                        outbox.into_store(),
                        &report,
                    )?;
                } else {
                    store = outbox.into_store();
                }
            }
        }
        self.application.replenish(&mut store)?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        if changed {
            self.publish_response(target.instance)?;
        }
        Ok(self)
    }
}

// Request keys use millisecond buckets. The directory samples them at
// whole seconds, and row expiry includes the last valid second.
fn bucket_expiry(time_ms: u64, interval_ms: u64) -> ProviderExpiry {
    let start = time_ms - time_ms % interval_ms;
    ProviderExpiry(Some((start.saturating_add(interval_ms - 1) / 1000) as i64))
}

/// The end of the freshness interval of a request. A plan from another compiler
/// can state a shorter interval than ours accepts. Time alone then issues its
/// request once per minute.
fn freshness_expiry(time_ms: u64, interval_ms: u64) -> ProviderExpiry {
    bucket_expiry(time_ms, interval_ms.max(MIN_PERIOD_SECONDS * 1000))
}

/// The end of the interval in which a request over `budget` is refused. A
/// budget of no requests refuses it in every interval.
fn budget_expiry(budget: &RuleBudget, time_ms: u64) -> ProviderExpiry {
    if budget.effects == 0 {
        return ProviderExpiry(None);
    }
    bucket_expiry(time_ms, budget_interval_ms(budget))
}

pub(crate) struct Responses<'a> {
    pub identity: &'a commonfabric_core_ir::identity::SpaceIdentity,
    pub effects: &'a Registry,
    pub can_write: &'a dyn Fn(PrincipalId) -> bool,
}

impl Responses<'_> {
    /// Read only the response for this viewer's current request key. This
    /// projection is side-effect free, including on one-shot reads.
    pub(crate) fn join_responses(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        policy: &BrowserPolicy,
        classes: &commonfabric_core_store::labels::LabelStore,
        caller: &commonfabric_core_exec::cfc::Session,
        world: &mut commonfabric_core_exec::World,
        labels: &mut LabelDictionary,
    ) -> Option<(ProviderExpiry, Vec<RuleId>)> {
        let plan = verified.executable();
        let instance = policy.instance;
        let time = (policy.time * 1000) as i64;
        let mut expiry = ProviderExpiry::default();
        let mut missing = vec![];
        for (&id, rule) in &plan.rules {
            if !matches!(rule.trigger, RuleTrigger::Demand { .. }) {
                continue;
            }
            let Some(input) = native::input(plan, id) else {
                continue;
            };
            if session_binding(plan, policy, rule.query) {
                return None;
            }
            // A request can change with the date although no view reads it.
            expiry.include(ProviderExpiry::clock(
                &plan.queries.get(&rule.query)?.inputs,
                policy.time,
            ));
            let slot = native::Slot {
                plan,
                instance,
                input,
                relation: RelationId(id.0),
            };
            let result = Evaluator::new(
                verified,
                world,
                caller,
                self.identity,
                &Default::default(),
                &Default::default(),
            )
            .query(
                rule.query,
                &[],
                labels,
                rule.budget.fuel,
                &mut Default::default(),
            )
            .ok()?;
            let [row] = result.rows.as_slice() else {
                return None;
            };
            let payload = row.field(FieldId(0)).ok()?;
            let disclosure = native::disclosure(&row.record, labels)?;
            let label = labels.join_ids(&result.existence, &disclosure).ok()?;
            if native::Request::idle(payload) {
                slot.idle(world, label);
                continue;
            }
            let Some((site, installer, binding)) =
                resolve_site(verified, instance, id, self.effects, time)
            else {
                slot.status(world, Some(Err("MissingPayer".into())), label);
                continue;
            };
            if label != labels.public() && !native::Request::is_generation(payload) {
                slot.status(world, Some(Err("Denied".into())), label);
                continue;
            }
            let sink = self.effects.specs().get(&binding.sink_id)?;
            let Some(class) = request_class(
                classes,
                labels,
                &label,
                caller,
                installer,
                sink,
                policy.time,
            )
            .filter(|_| (self.can_write)(installer)) else {
                slot.status(world, Some(Err("Denied".into())), label);
                continue;
            };
            let Some(mut request) = native::Request::encode(payload, labels) else {
                slot.status(world, Some(Err("Destination".into())), label);
                continue;
            };
            request.label = label;
            let key = request.key(&site, binding.sink_id, class, time as u64);
            if let Some(interval) = site.freshness_interval_ms {
                expiry.include(freshness_expiry(time as u64, interval.get()));
            }
            let error =
                at_limit(world, &site, &rule.budget, class, time).then(|| "Budget".to_owned());
            // A durable pending row already has a dispatcher. A missing
            // response over budget limits reuse of this projection to the
            // current budget interval.
            if !world.rows.contains_key(&commonfabric_core_exec::RowKey {
                relation: slot.relation,
                id: commonfabric_core_ir::identity::Id::from_bytes(key.row_id(self.identity)),
            }) {
                if error.is_some() {
                    expiry.include(budget_expiry(&rule.budget, time as u64));
                } else {
                    missing.push(id);
                }
            }
            request.join(world, labels, self.identity, slot, key, error)?;
        }
        Some((expiry, missing))
    }
}

#[test]
fn demand_expiry_includes_only_seconds_in_the_current_bucket() {
    assert_eq!(bucket_expiry(12_000, 10_000).0, Some(19));
    assert_eq!(bucket_expiry(20_000, 10_000).0, Some(29));
    assert_eq!(bucket_expiry(3_000, 2_250).0, Some(4));
    assert_eq!(bucket_expiry(3_000, 250).0, Some(3));
}

#[test]
fn time_alone_ends_a_freshness_interval_at_most_once_per_minute() {
    assert_eq!(freshness_expiry(61_000, 1).0, Some(119));
    assert_eq!(freshness_expiry(61_000, 60_000).0, Some(119));
    assert_eq!(freshness_expiry(61_000, 90_000).0, Some(89));
}

#[test]
fn a_budget_of_no_requests_has_no_later_interval_to_wait_for() {
    let budget = |effects| RuleBudget {
        fuel: 1,
        effects,
        interval_seconds: 2,
    };
    assert_eq!(budget_expiry(&budget(1), 12_500).0, Some(13));
    assert_eq!(budget_expiry(&budget(0), 12_500).0, None);
}
