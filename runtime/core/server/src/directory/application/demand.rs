//! Compiled demand uses the subscriber's query context. The person who reads
//! asks, with their own access. The request row owns coalescing across restarts.

use super::{
    BrowserPolicy, Execution, InstancePlan, Live, Peer, Projection, ProviderExpiry, Subscription,
};
use crate::{
    HostResult,
    connectors::{Charge, Counted, Rates, Registry, Service, UnsentRequests, note_refusal},
    directory::CreationPolicy,
    lifecycle::{
        chain::{SessionLimits, Verified},
        now,
    },
    protocol::{ReasonClass, Unsupported},
    queue::journal,
};
use commonfabric_core_exec::{
    Datum, Reference, Refusal, RowKey, Value, World,
    across::transfer,
    demand::Consumer,
    eval::{Evaluator, constant_datum},
    outbox::{
        DerivedRequestKey, DerivedRequests, OutboxCheck, SinkSpec,
        derived::{Asking, Binding, Demand, DerivedFailure, Site, request_digest, request_fuel},
        native, sender_facts,
    },
    requests::{Asked, Classes, Host},
    roles::{Role, SpaceRoles, role},
    space_instance::{PrincipalId, SpaceInstance},
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Access, Clearance, Label, LabelDictionary, Recipient};
use commonfabric_core_store::{
    binding::Store,
    daily::DAY_MS,
    events::{Admission, AdmissionConfig, EventAdmission},
    outbox::Outbox,
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
};

/// A request with no stored response, as one projection computed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Missing {
    pub rule: RuleId,
    /// The row that the response would have.
    pub response: [u8; 32],
    /// The caller arguments of the rule's query.
    pub rows: Vec<RowKey>,
    /// Text from the labeled projection of a page or rule.
    pub embedding: Option<Text>,
    /// Covers the control flow that reached the request.
    pub label: Label,
    /// When the rate of EFFECT-29 next admits a request of this person.
    pub held_until: Option<u64>,
}

/// The people whose access a page's requests can have.
pub(crate) struct Askers {
    pub roles: SpaceRoles,

    /// The principal of the session if it may read the space, and then the
    /// person whom the session reads for.
    pub people: Vec<PrincipalId>,

    /// For whom the requests count.
    pub payer: Charge,
}

impl Askers {
    /// Requests count for the person whose event began the chain, or for
    /// the first reader of the session when a page asks.
    pub(crate) fn of(
        actor: PrincipalId,
        session: Option<&Verified>,
        space: [u8; 32],
        roles: SpaceRoles,
        began: Option<PrincipalId>,
    ) -> Self {
        let reads = |person| role(person, &roles).is_some_and(Role::can_read);
        let own = reads(actor) && session.is_none_or(|session| session.admits_space(&roles));
        let person = session
            .filter(|session| session.admits_read_space(&roles))
            .and_then(|session| session.reader(&space))
            .filter(|&person| person != actor && reads(person));
        let people = own.then_some(actor).into_iter().chain(person);
        let people = people.collect::<Vec<_>>();
        let payer = roles.payer(
            space,
            began.or_else(|| people.first().copied()).unwrap_or(actor),
        );
        Self {
            roles,
            people,
            payer: Charge {
                person: payer,
                space,
                unattended: false,
            },
        }
    }
}

/// Who reads the values that need the requests.
#[derive(Clone, Copy)]
pub(in crate::directory) struct Reader<'a> {
    pub actor: PrincipalId,
    pub peer: Option<&'a Peer>,
    pub consumer: Consumer,
    /// The person whose event began the chain in which a rule reads them, or the
    /// name of the limits that their session had, with these limits. For a view,
    /// the limits of the viewer's session if it has any.
    pub cause: Option<(PrincipalId, Option<&'a SessionLimits>)>,
    /// The person for whom the requests of a rule count.
    pub payer: Option<PrincipalId>,
    /// Whether they belong to a chain that nobody started (EFFECT-87).
    pub unattended: bool,
}

impl<'a> Reader<'a> {
    fn viewer(peer: &'a Peer, sub: u32) -> HostResult<Self> {
        Ok(Self {
            actor: peer.session.principal,
            peer: Some(peer),
            consumer: Consumer::Subscription {
                session: u64::from_le_bytes(peer.id[..8].try_into()?),
                id: sub.into(),
            },
            // A read grant can change who asks the service. It gives no
            // authority to act as the grantor when the answer arrives.
            cause: match peer.verified.limits() {
                Some(limits) => Some((PrincipalId(limits.name), Some(limits))),
                None if peer.verified.has_read_grant() => Some((peer.session.principal, None)),
                None => None,
            },
            payer: None,
            unattended: false,
        })
    }

    /// Whose access the requests can have, and for whom they count.
    fn askers(&self, core: &SpaceInstance) -> Askers {
        let roles = SpaceRoles::new(core.store().members());
        let space = core.space_id();
        // The rule of another person can run in this session.
        let session = self
            .peer
            .filter(|peer| peer.session.principal == self.actor)
            .map(|peer| &peer.verified);
        let mut askers = Askers::of(self.actor, session, space, roles, self.payer);
        askers.payer.unattended = self.unattended;
        askers
    }

    /// A rule reads whether or not its writer is still connected (EFFECT-19).
    fn reads(&self) -> bool {
        matches!(self.consumer, Consumer::Rule(_)) || self.peer.is_some_and(Peer::accepts_demand)
    }
}

/// The requests of one rule that a projection asked for together.
pub(in crate::directory) struct Activation {
    pub(super) id: RuleId,
    pub(super) site: Site,
    installed: InstancePlan,
    /// The payload tuple that a client supplied to an embedding site.
    parameters: Vec<Literal>,
    asked: Vec<Missing>,
    binding: Binding,
    limits: Vec<Limit>,
    time: i64,
    /// The responses whose requests can pass in a later interval.
    waits: RefCell<BTreeSet<[u8; 32]>>,
    /// The person whose access each request has.
    people: RefCell<BTreeMap<[u8; 32], PrincipalId>>,
}

/// Binds the compiler's linked effect, receiver and relation together.
pub(super) fn resolve(
    live: &Live,
    installed: &InstancePlan,
    instance: [u8; 32],
    id: RuleId,
    time: i64,
    unattended: bool,
) -> Option<(Site, Binding, Vec<Limit>)> {
    let roles = SpaceRoles::new(live.core.store().members());
    let verified = installed.plan.verified();
    let effects = &live.application.effects;
    let (site, service) = find_site(&verified, instance, id, effects).ok()?;
    let service = service?;
    let budget = &verified.executable().rules[&id].budget;
    let limits = Limit::of(&site, service.spec, budget, effects, unattended);
    let sends = service.spec.repeatable && service.spec.serves(&roles);
    let mut binding = bind(&service, budget.effects, time);
    if let Some(embed) = effects.embeddings.get(&binding.sink_id) {
        binding.parameters = embed.parameters();
    }
    sends.then_some((site, binding, limits))
}

/// Finds the site whose requests this handler answers. The service is not needed
/// for its answer.
pub(super) fn answered_by(
    installed: &InstancePlan,
    instance: [u8; 32],
    receiver: u32,
) -> Option<Site> {
    Site::answered_by(&installed.plan.verified(), instance, receiver)
}

/// Finds the site that owns a page's answers and the service for new requests.
fn find_site<'a>(
    verified: &commonfabric_core_exec::VerifiedPlan,
    instance: [u8; 32],
    id: RuleId,
    registry: &'a Registry,
) -> Result<(Site, Option<Service<'a>>), &'static str> {
    const UNSUPPORTED: &str = "Unsupported";
    let plan = verified.executable();
    let rule = plan.rules.get(&id).ok_or(UNSUPPORTED)?;
    let def = plan.effects.get(&EffectId(id.0)).ok_or(UNSUPPORTED)?;
    let service = registry.service(&def.sink);
    if let Some(service) = &service
        && registry.embeddings.contains_key(&service.spec.sink_id)
            != plan.embedding_sink(id).is_some()
    {
        return Err("Destination");
    }
    let name = std::str::from_utf8(def.sink.index_key()).map_err(|_| UNSUPPORTED)?;
    let site = Site::from_plan(verified, instance, id, name).map_err(|_| UNSUPPORTED)?;
    if !matches!(rule.principal, RulePrincipal::InstalledBy)
        || plan.relations[&site.relation.relation].scope != Scope::PerSpace
    {
        return Err(UNSUPPORTED);
    }
    Ok((site, service))
}

/// Binds the requests of a page to the service.
fn bind(service: &Service<'_>, max_requests: u32, time: i64) -> Binding {
    let lifetime = i64::try_from(service.lifetime.as_millis()).unwrap_or(i64::MAX);
    Binding {
        sink_id: service.spec.sink_id,
        parameters: vec![],
        allow_demand: true,
        expires_at_ms: time.saturating_add(lifetime),
        debounce_ms: 0,
        max_requests,
        charge_per_request: 0,
        charge_limit: 0,
        interval_ms: NonZeroU64::MIN,
    }
}

impl Subscription {
    /// Whether somebody can subscribe to an internal request view. That is
    /// possible only at a configured demand site. The compiler projects the caller
    /// tuple without reading state.
    pub(super) fn serves(&self, live: &Live, installed: &InstancePlan, time: i64) -> Option<()> {
        let (&id, _) = installed.plan.rules.iter().find(
            |(_, r)| matches!(r.trigger, RuleTrigger::Demand { view } if view == self.window.slot),
        )?;
        if installed.plan.reply(id).is_some() {
            return None;
        }
        resolve(live, installed, self.instance(), id, time, false).map(|_| ())
    }

    pub(in crate::directory) fn activation(
        &self,
        live: &Live,
        peer: &Peer,
        parameters: &[u8],
    ) -> Option<Vec<Activation>> {
        if self.window.plan.rules.is_empty() {
            return None;
        }
        Self::activation_for(
            live,
            self.instance(),
            Some(self.window.slot),
            commonfabric_core_abi::view_parameters(parameters)?,
            &self.missing_requests,
            false,
            || self.current(live, peer, None),
        )
    }

    fn activation_for(
        live: &Live,
        instance: [u8; 32],
        slot: Option<ViewId>,
        parameters: Vec<Literal>,
        missing: &[Missing],
        unattended: bool,
        current: impl Fn() -> Option<InstancePlan>,
    ) -> Option<Vec<Activation>> {
        let installed = current()?;
        let time = (now() / 1000 * 1000) as i64;
        let mut calls = vec![];
        for (&id, rule) in &installed.plan.rules {
            let RuleTrigger::Demand { view } = rule.trigger else {
                continue;
            };
            // Only an embedding takes its payload from a client. The server
            // computes the payload of a request that has a typed response.
            let direct = Some(view) == slot && installed.plan.reply(id).is_none();
            let asked = missing
                .iter()
                .filter(|asked| asked.rule == id)
                .cloned()
                .collect::<Vec<_>>();
            if !direct && asked.is_empty() {
                continue;
            }
            let resolved = resolve(live, &installed, instance, id, time, unattended);
            let Some((site, binding, limits)) = resolved else {
                continue;
            };
            calls.push(Activation {
                id,
                site,
                installed: current()?,
                parameters: if direct { parameters.clone() } else { vec![] },
                asked,
                binding,
                limits,
                time,
                waits: Default::default(),
                people: Default::default(),
            });
        }
        (!calls.is_empty()).then_some(calls)
    }
}

/// A page saw a different request before dispatch recomputed its inputs.
/// The delegated reader must still be the sender of the current request.
#[cfg(test)]
pub(super) fn check_recomputed_sender(
    live: &Live,
    instance: [u8; 32],
    rule: RuleId,
    row: [u8; 32],
    person: PrincipalId,
) -> HostResult<()> {
    let peer = live
        .subscribers
        .values()
        .find_map(|s| s.peer.upgrade())
        .unwrap();
    let missing = Missing {
        rule,
        response: [0; 32],
        rows: vec![],
        embedding: None,
        label: Label::default(),
        held_until: None,
    };
    let calls =
        Subscription::activation_for(live, instance, None, vec![], &[missing], false, || {
            live.instance_plan(&peer, instance, None)
        })
        .unwrap();
    let [call] = calls.as_slice() else {
        panic!("Expected one request")
    };
    let reader = Reader::viewer(&peer, 1)?;
    let mut fuel = u64::MAX;
    call.arguments(
        &live.execution(),
        &reader,
        &mut LabelDictionary::new(),
        &mut fuel,
    )
    .unwrap();
    assert_eq!(call.people.borrow().get(&row), Some(&person));
    Ok(())
}

/// How many requests of one person something takes in an interval.
pub(super) struct Limit {
    what: Counted,
    requests: u32,
    interval_ms: u64,
}

impl Limit {
    /// The limits under which a request of this call is counted. The plan states
    /// the interval of the call, and only that one.
    fn of(
        site: &Site,
        sink: &SinkSpec,
        budget: &RuleBudget,
        effects: &Registry,
        unattended: bool,
    ) -> Vec<Self> {
        let day = effects
            .daily(&sink.sink_id, unattended)
            .map(|requests| Self {
                what: Counted::Day { unattended },
                requests,
                interval_ms: DAY_MS,
            });
        let mut limits = vec![
            Self {
                what: Counted::Call(site.instance, site.call_site),
                requests: budget.effects,
                interval_ms: budget.interval_seconds.saturating_mul(1000).max(1),
            },
            Self {
                what: Counted::Service(sink.sink_id),
                requests: sink.max_requests,
                interval_ms: Rates::SERVICE_INTERVAL_MS,
            },
        ];
        limits.extend(day);
        limits
    }

    /// When the interval that contains `time` ends.
    fn end(&self, time: u64) -> u64 {
        (time / self.interval_ms + 1).saturating_mul(self.interval_ms)
    }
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

impl Activation {
    /// The rows that the request reads, and whether another space was in use when
    /// they were loaded. For a session they include the members of other
    /// instances. A member in a space that is in use is withheld.
    fn rows(&self, execution: &Execution, reader: &Reader) -> (Option<Projection>, bool) {
        let (instance, installed) = (self.site.instance, &self.installed);
        let (Some(peer), Some(live)) = (reader.peer, execution.live) else {
            let rows = execution.project_for(reader.actor, reader.peer, instance, installed, false);
            return (rows, false);
        };
        let named = crate::exec_core::cursor::rule(&installed.plan, self.id);
        let windows = Default::default();
        let notes = &live.notes;
        // The page does not wait for what the request waits for.
        let before = (notes.busy_sources.take(), notes.blocked.take());
        notes.remote.borrow_mut().request = true;
        let limit = peer.limit(live);
        let rows = live.projection_of(
            peer,
            instance,
            installed,
            false,
            named,
            &windows,
            None,
            limit.as_ref(),
            true,
            reader.payer,
            execution.event_labels,
        );
        notes.remote.borrow_mut().request = false;
        notes.blocked.replace(before.1);
        (rows, !notes.busy_sources.replace(before.0).is_empty())
    }

    /// Computes each request again and checks it before transferring it to the
    /// dispatch handler. A request that no longer passes is left out.
    pub(super) fn arguments(
        &self,
        execution: &Execution,
        reader: &Reader,
        labels: &mut LabelDictionary,
        fuel: &mut u64,
    ) -> Result<Vec<Datum>, super::event::Unprepared> {
        let verified = &self.installed.plan.verified();
        // A request waits like one over the rate if it reads a space that is in
        // use, or if its rows cannot be loaded meanwhile.
        let (viewer, busy) = self.rows(execution, reader);
        let missing = match busy {
            true => ReasonClass::Budget,
            false => ReasonClass::Unavailable,
        };
        let mut viewer = viewer.ok_or(missing)?;
        let (session, _) = viewer.policy.session(&viewer.session, 0, &viewer.labels)?;
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            verified,
            &viewer.world,
            &session,
            &execution.application.identity,
            &bindings,
            &authority,
        );
        let rule = &self.installed.plan.rules[&self.id];
        if session_binding(&self.installed.plan, &viewer.policy, rule.query) {
            return Err(ReasonClass::Unsupported(Unsupported::TabValue).into());
        }
        let whole = *fuel;
        let mut compute = |params: &[Datum],
                           labels: &mut LabelDictionary|
         -> Result<Datum, super::event::Unprepared> {
            let mut work = Default::default();
            viewer.world.withheld.take_read();
            let result = eval.query(rule.query, params, labels, *fuel, &mut work);
            let result = match result {
                // The query can go on without a value that was not loaded.
                _ if viewer.world.withheld.take_read().is_some() => {
                    return Err(super::event::Unprepared::from(missing));
                }
                Ok(result) => result,
                // A request that alone needs more than all fuel never passes.
                Err(Refusal::Limit) if *fuel == whole => return Err(ReasonClass::Invalid.into()),
                Err(refusal) => return Err(refusal.into()),
            };
            *fuel = fuel.saturating_sub(work.fuel_used);
            let [row] = result.rows.as_slice() else {
                return Err(ReasonClass::Invalid.into());
            };
            let mut record = row.record.clone();
            let disclosure = native::disclosure(&record, labels)
                .ok_or_else(|| super::event::Unprepared::fault("request label"))?;
            record.label = labels
                .join_ids(&result.existence, &disclosure)
                .map_err(super::event::Unprepared::fault)?;
            Ok(record)
        };
        if self.asked.is_empty() {
            let params = self
                .parameters
                .iter()
                .map(|v| constant_datum(v, &viewer.labels.public()))
                .collect::<Vec<_>>();
            let record = compute(&params, &mut viewer.labels)?;
            let public = viewer.labels.public();
            Refusal::checked(
                viewer
                    .labels
                    .check_write(&record.label, &public)
                    .map_err(super::event::Unprepared::fault)?,
            )?;
            return Ok(vec![transfer(&record, &viewer.labels, labels)?]);
        }
        let requests = Requests::new(
            verified,
            &viewer.policy,
            &viewer.classes,
            &session,
            &execution.application.effects,
            execution.core.map(|core| reader.askers(core)),
        );
        self.waits.borrow_mut().clear();
        self.people.borrow_mut().clear();
        let mut arguments = vec![];
        let mut refused = super::event::Unprepared::from(ReasonClass::Invalid);
        for asked in &self.asked {
            let mut accept = || {
                let branch = viewer
                    .labels
                    .intern(asked.label.clone())
                    .map_err(super::event::Unprepared::fault)?;
                let (params, embed) = if let Some(text) = &asked.embedding {
                    let binding = execution
                        .application
                        .effects
                        .embeddings
                        .get(&self.binding.sink_id)
                        .ok_or(ReasonClass::Invalid)?;
                    let request = native::Request::embedding(
                        text,
                        branch.clone(),
                        binding.model_id,
                        binding.dimension,
                    );
                    let params = vec![
                        Datum::new(Value::Text(text.clone()), branch.clone()),
                        Datum::new(
                            Value::Bytes(Bytes(binding.digest(&request.bytes).to_vec())),
                            branch.clone(),
                        ),
                    ];
                    (params, Some(request))
                } else {
                    let params = asked
                        .rows
                        .iter()
                        .map(|key| {
                            Datum::new(
                                Value::Reference(Reference::Row(key.clone())),
                                branch.clone(),
                            )
                        })
                        .collect();
                    (params, None)
                };
                let mut record = compute(&params, &mut viewer.labels)?;
                record.label = viewer
                    .labels
                    .join_ids(&record.label, &branch)
                    .map_err(super::event::Unprepared::fault)?;
                let Value::Record(fields) = &*record.value else {
                    return Err(ReasonClass::Invalid.into());
                };
                let payload = fields.get(&0).ok_or(ReasonClass::Invalid)?;
                let mut request = if let Some(request) = embed {
                    if !matches!(&*payload.value, Value::Text(t) if t.index_key() == request.bytes)
                    {
                        return Err(ReasonClass::Invalid.into());
                    }
                    request
                } else {
                    native::Request::encode(
                        payload,
                        &mut viewer.labels,
                        Some((&self.installed.plan, self.id)),
                    )
                    .ok_or(ReasonClass::Invalid)?
                };
                if request_fuel(&request.bytes) > whole {
                    return Err(ReasonClass::Invalid.into());
                }
                request.label = record.label.clone();
                let (mut key, person) = requests.ask(self.id, &request, &mut viewer.labels)?;
                requests
                    .reserve(&self.limits)
                    .map_err(|_| ReasonClass::Budget)?;
                let argument = transfer(&record, &viewer.labels, labels)?;
                // The inputs and the freshness interval may have changed since
                // the page asked. Dispatch uses this activation's clock.
                key.freshness_bucket = self.site.freshness_bucket(self.time as u64);
                let row = key.row_id(&execution.application.identity);
                self.people.borrow_mut().insert(row, person);
                Ok(argument)
            };
            match accept() {
                Ok(argument) => arguments.push(argument),
                // Only a request over the rate, over the fuel that the ones
                // before it left, or that reads a space in use can pass later.
                Err(super::event::Unprepared::Refused(reason))
                    if reason.class() == ReasonClass::Budget =>
                {
                    self.waits.borrow_mut().insert(asked.response);
                }
                Err(
                    fault @ super::event::Unprepared::Answer(
                        crate::protocol::call::Disposition::Fault,
                    ),
                ) => return Err(fault),
                Err(reason) => refused = reason,
            }
        }
        match (arguments.is_empty(), self.waits.borrow().is_empty()) {
            (false, _) => Ok(arguments),
            (true, false) => Err(ReasonClass::Budget.into()),
            (true, true) => Err(refused),
        }
    }

    /// Checks the request tuple against the bound sink and freshness. Returns
    /// the bytes to send and the author's key.
    pub(super) fn payload(
        &self,
        payload: &Datum,
        labels: &LabelDictionary,
    ) -> Result<(Vec<u8>, Vec<u8>), super::event::Unprepared> {
        let Value::Record(fields) = &*payload.value else {
            return Err(ReasonClass::Invalid.into());
        };
        let field = |i| {
            fields
                .get(&i)
                .map(|d| &*d.value)
                .ok_or(ReasonClass::Invalid)
        };
        if fields.len() == 2 && self.installed.plan.reply(self.id).is_some() {
            let interval = self.site.freshness_interval_ms.map_or(0, NonZeroU64::get);
            if !matches!(field(1)?,Value::Int(v) if *v>=0 && *v as u64==interval) {
                return Err(ReasonClass::Invalid.into());
            }
            let data = fields.get(&0).ok_or(ReasonClass::Invalid)?;
            let request = native::Request::of_page(data, Some((&self.installed.plan, self.id)))
                .ok_or(ReasonClass::Invalid)?;
            return Ok((request.bytes, request.key));
        }
        let bytes = match field(0)? {
            Value::Text(v) => v.index_key().to_vec(),
            Value::Bytes(v) => v.0.clone(),
            _ => return Err(ReasonClass::Invalid.into()),
        };
        let digest = request_digest(self.binding.sink_id, &self.binding.parameters, &bytes);
        let interval = self.site.freshness_interval_ms.map_or(0, NonZeroU64::get);
        // A client can supply the parameters of an internal view only for a
        // public request. A server projection carries the text's own label.
        if self.asked.is_empty()
            && (payload.label != labels.public()
                || fields.values().any(|v| !labels.is_public(&v.label)))
        {
            return Err(ReasonClass::Unsupported(Unsupported::Argument).into());
        }
        if fields.len() != 3
            || !matches!(field(1)?, Value::Bytes(v) if v.0 == digest)
            || !matches!(field(2)?, Value::Int(v) if *v >= 0 && *v as u64 == interval)
        {
            return Err(ReasonClass::Invalid.into());
        }
        Ok((bytes, self.binding.parameters.clone()))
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
        let now = now();
        let due = self
            .application
            .held_demand
            .extract_if(.., |_, at| *at <= now);
        self.application
            .refresh_demand
            .extend(due.map(|(id, _)| id));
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
                        Some(request.view),
                        request.params,
                        &missing,
                        false,
                        || {
                            self.instance_plan(&peer, instance, None)
                                .filter(|p| p.hash == request.plan)
                        },
                    )
                {
                    calls.retain(|call| !call.asked.is_empty());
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
                calls.retain(|call| !call.asked.is_empty());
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
        let held;
        (self, _, held) = self.send(&Reader::viewer(peer, sub)?, calls, settings)?;
        if let Some(at) = held {
            self.application.held_demand.insert((peer.id, sub), at);
            // The delivery task waits for the earliest held request.
            self.application.pending = true;
        }
        Ok(self)
    }

    /// Sends the requests that the query of an issue's rule read. The result
    /// says whether a request was sent and when a held request can be.
    pub(super) fn send_for_rule(
        self,
        reader: &Reader,
        (instance, installed): ([u8; 32], &InstancePlan),
        missing: &[Missing],
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        let current = || {
            let id = Id::from_bytes(instance);
            self.installation(id, reader.actor, installed.hash).ok()?
        };
        let unattended = reader.unattended;
        let calls = Subscription::activation_for(
            &self,
            instance,
            None,
            vec![],
            missing,
            unattended,
            current,
        );
        self.send(reader, calls.unwrap_or_default(), settings)
    }

    fn send(
        mut self,
        reader: &Reader,
        calls: Vec<Activation>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        let mut sent = false;
        let mut held = None;
        for mut call in calls {
            if !reader.reads() {
                break;
            }
            let time = call.time as u64;
            if !call.asked.is_empty() {
                let due = |asked: &Missing| asked.held_until.is_none_or(|at| at <= time);
                let later = call.asked.iter().filter(|a| !due(a));
                held = held
                    .into_iter()
                    .chain(later.filter_map(|a| a.held_until))
                    .min();
                call.asked.retain(due);
                if call.asked.is_empty() {
                    continue;
                }
            }
            let (changed, later);
            (self, changed, later) = self.send_one(reader, call, settings)?;
            sent |= changed;
            held = held.into_iter().chain(later).min();
        }
        Ok((self, sent, held))
    }

    /// Sends the requests of one rule in one commit (EFFECT-28). The result
    /// says whether one was sent, and when to try again if one is left.
    fn send_one(
        mut self,
        reader: &Reader,
        call: Activation,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        let target = call.site.target();
        let time = call.time;
        self = self.with_ingress()?;
        let Some(Admission::New(entry)) =
            self.application
                .reserved()?
                .admit(reader.actor, target, None, time, time)?
        else {
            return Err("Missing demand ingress".into());
        };
        let mut seed = [0; 32];
        getrandom::fill(&mut seed)?;
        let queued = entry.queue(call.installed.hash.0, vec![], None, time, seed);
        let prepared = self.execution().run(
            super::event::Input::Demand(reader, &call),
            &call.installed,
            target.instance,
            HandlerId(target.handler),
            &queued,
            &self.application.effects,
        );
        let previous = self.application.effects.answers.get(
            self.core.space_id(),
            call.id.0,
            call.site.call_site.0,
            call.installed.plan.effects[&EffectId(call.id.0)]
                .sink
                .index_key(),
            Some(call.binding.sink_id),
        );
        let payer = reader.askers(&self.core).payer;
        let people = call.people.take();
        let mut store = self.core.into_store()?;
        let mut changed = false;
        // A later interval has a new rate, and what could not be read can be
        // there by then. No other refusal ends by itself.
        let all_wait = matches!(&prepared, Err(reason) if reason.class() == ReasonClass::Budget);
        let mut waits = call.waits.take();
        if let Ok((overlay, requests, effects)) = prepared
            && overlay.commit_decision.applied()
            && overlay.upserts.is_empty()
            && overlay.deletes.is_empty()
            && !requests.is_empty()
            && reader.reads()
        {
            // Another page of this person can have sent since this one counted.
            let mut binding = call.binding.clone();
            let left = call.limits.iter().map(|limit| {
                let rates = self.application.effects.rates();
                let sent = rates.sent(limit.what, payer.of(limit.what), time as u64);
                limit.requests.saturating_sub(sent)
            });
            binding.max_requests = left.min().unwrap_or(0);
            let mut derived = DerivedRequests::new(call.site.clone(), binding);
            let mut unanswered = BTreeSet::new();
            let mut keys = vec![];
            for request in requests {
                let bytes = &request.payload_bytes;
                let digest = request_digest(call.binding.sink_id, &request.replay_key, bytes);
                let key = DerivedRequestKey {
                    instance: target.instance,
                    call_site: call.site.call_site,
                    digest,
                    label_class: request.request_label,
                    freshness_bucket: call.site.freshness_bucket(time as u64),
                };
                let row = key.row_id(&self.application.identity);
                let relation = call.site.relation;
                if self
                    .reader
                    .borrow_mut()
                    .read(|s| s.get(relation, &row))?
                    .is_some()
                {
                    continue;
                }
                // The input can change between reading a page and sending its
                // request. Check the recomputed value for an answer too.
                if let Some(dest) = previous {
                    let old = key
                        .with_sink(dest.sink, &request.replay_key, &request.payload_bytes)
                        .row_id(&self.application.identity);
                    if self
                        .reader
                        .borrow_mut()
                        .read(|s| s.get(relation, &old))?
                        .is_some_and(|r| {
                            r.fields.get(&8)
                                != Some(&commonfabric_core_store::schema::Value::Int(0))
                        })
                    {
                        continue;
                    }
                }
                unanswered.insert(row);
                keys.push((key, row));
                derived.demand_answer(
                    Demand {
                        consumer: reader.consumer,
                        row,
                    },
                    // A request that no page computed has only the access of
                    // the session.
                    Asking {
                        person: people.get(&row).copied().unwrap_or(reader.actor),
                        payer: payer.person,
                    },
                    (request.request_label, digest),
                    request.payload_bytes,
                    time as u64,
                );
            }
            if !unanswered.is_empty() {
                super::event::record_classes(&mut store, &effects.staged_labels)?;
                crate::directory::restore::replace_causes(&store, &unanswered, reader.cause)?;
                let mut outbox = outbox(store)?;
                let check = OutboxCheck {
                    sinks: self.application.effects.specs(),
                };
                if reader.reads() {
                    let report = derived.fire(&mut outbox, &check, queued)?;
                    self.application.pending |= !report.outbox.is_empty();
                    changed = !report.changed.is_empty();
                    let sent = u32::try_from(report.outbox.len())?;
                    waits.extend(keys.iter().filter_map(|(key, row)| {
                        (derived.refusal(key) == Some(&DerivedFailure::Budget)).then_some(*row)
                    }));
                    store = Self::install_batch(
                        &mut self.engine,
                        &mut self.application,
                        outbox.into_store(),
                        &report,
                    )?;
                    for limit in &call.limits {
                        let interval = (time as u64, limit.end(time as u64));
                        let of = (limit.what, payer.of(limit.what));
                        let rates = self.application.effects.rates();
                        rates.add_stored(&mut store, of, interval, sent);
                    }
                } else {
                    store = outbox.into_store();
                }
            }
        }
        self.application.replenish(&mut store)?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        // The page computes a request itself, and it cannot see that its rule
        // did not make the same one. If something was sent, the page is evaluated
        // again and asks for what is left.
        let mut failed = BTreeSet::new();
        let settled = !all_wait && !changed && reader.reads();
        let unsent = self.application.effects.unsent();
        for asked in &call.asked {
            let (relation, response) = (call.site.relation, asked.response);
            let mut reader = self.reader.borrow_mut();
            let key = (response, asked.label.clone());
            if reader.read(|s| s.get(relation, &response))?.is_some() {
                unsent.remove(&target.instance, &key);
            } else if settled
                && !waits.contains(&response)
                && unsent.insert(target.instance, key.clone())
            {
                failed.insert(key);
            }
        }
        if !failed.is_empty() {
            let name = &call.installed.plan.effects[&EffectId(call.id.0)].sink;
            let name = String::from_utf8_lossy(name.index_key());
            note_refusal(&name, "its rule could not make the request of a page");
        }
        if changed || !failed.is_empty() {
            self.publish_response(target.instance)?;
        }
        if !failed.is_empty() {
            self = self.refresh_unsent(&failed)?;
        }
        let rates = self.application.effects.rates().clone();
        let full = |limit: &&Limit| {
            rates.sent(limit.what, payer.of(limit.what), time as u64) >= limit.requests
        };
        // Two pages can ask for the last request of a day. The other one was told
        // that its request is pending, and has to learn that it waits so long.
        let mut days = call
            .limits
            .iter()
            .filter(|l| matches!(l.what, Counted::Day { .. }));
        if !waits.is_empty()
            && matches!(reader.consumer, Consumer::Subscription { .. })
            && days.any(|limit| full(&limit))
        {
            self.publish_response(target.instance)?;
            let waiting = call
                .asked
                .iter()
                .filter(|asked| waits.contains(&asked.response))
                .map(|asked| (asked.response, asked.label.clone()))
                .collect();
            self = self.refresh_unsent(&waiting)?;
        }
        let complete = !all_wait && waits.is_empty();
        let later = (!complete).then(|| {
            let time = time as u64;
            let full = call.limits.iter().filter(full);
            let end = full.map(|limit| limit.end(time)).max();
            end.unwrap_or(time + Rates::SERVICE_INTERVAL_MS)
        });
        Ok((self, changed, later))
    }

    /// When the first request over the rate can be sent.
    pub(in crate::directory) fn held_demand(&self) -> Option<i64> {
        let first = self.application.held_demand.values().min()?;
        Some(*first as i64)
    }
}

// Request keys use millisecond buckets. The directory samples them at
// whole seconds, and row expiry includes the last valid second.
fn bucket_expiry(time_ms: u64, interval_ms: u64) -> ProviderExpiry {
    let start = time_ms - time_ms % interval_ms;
    ProviderExpiry(Some((start.saturating_add(interval_ms - 1) / 1000) as i64))
}

/// Where a rule's requests go.
struct Route {
    site: Site,
    sink: Option<SinkSpec>,
    service_id: [u8; 32],
    previous: Option<[u8; 32]>,

    /// An error says why no request can be sent now. A page still shows the
    /// stored answers.
    open: Result<Vec<Limit>, &'static str>,
    fuel: u64,
    /// The end of the date or period that the request reads. A view that shows
    /// the response does not declare that input.
    clock: ProviderExpiry,
}

/// Names the responses that one viewer's projection reads, and collects the
/// requests that have none. The projection sends nothing itself.
pub(crate) struct Requests {
    time: i64,
    /// The people who can ask, with what is known of each.
    askers: Vec<(PrincipalId, Clearance)>,

    /// For whom the requests count.
    payer: Option<Charge>,
    /// An error stands for a rule whose answers cannot be named.
    routes: BTreeMap<RuleId, Result<Route, &'static str>>,
    classes: Classes,

    /// The requests of the current interval, with those that the projection made.
    sent: RefCell<BTreeMap<Counted, u32>>,
    missing: RefCell<BTreeMap<Id, Missing>>,
    /// The stored responses without an answer that the projection reads.
    waiting: RefCell<BTreeSet<[u8; 32]>>,
    /// Whether a request that can still be sent reads as pending and not as an
    /// error.
    waits: Cell<bool>,
    /// The instance whose rules send the requests.
    instance: [u8; 32],
    unsent: UnsentRequests,
    rates: Rates,
}

impl Requests {
    pub(crate) fn new(
        verified: &commonfabric_core_exec::VerifiedPlan,
        policy: &BrowserPolicy,
        classes: &commonfabric_core_store::labels::LabelStore,
        caller: &commonfabric_core_exec::cfc::Session,
        effects: &Registry,
        space: Option<Askers>,
    ) -> Self {
        let plan = verified.executable();
        let time = (policy.time * 1000) as i64;
        let routes = plan
            .rules
            .iter()
            .filter(|&(&id, _)| plan.response_field(id).is_some())
            .map(|(&id, rule)| {
                let route = || {
                    if session_binding(plan, policy, rule.query) {
                        return Err("Unsupported");
                    }
                    let space = space.as_ref().ok_or("Unsupported")?;
                    let (site, service) = find_site(verified, policy.instance, id, effects)?;
                    let sink = service.map(|s| s.spec.clone());
                    let current = sink.as_ref().map(|s| s.sink_id);
                    let previous = effects.answers.get(
                        space.payer.space,
                        id.0,
                        site.call_site.0,
                        plan.effects[&EffectId(id.0)].sink.index_key(),
                        current,
                    );
                    let service_id = current
                        .or_else(|| previous.map(|p| p.service))
                        .ok_or("MissingService")?;
                    let open = match &sink {
                        None => Err("MissingService"),
                        Some(sink) if !sink.repeatable => {
                            let name = &plan.effects[&EffectId(id.0)].sink;
                            let name = String::from_utf8_lossy(name.index_key());
                            note_refusal(&name, "a page can only read, with GET");
                            Err("Destination")
                        }
                        Some(sink) if !sink.serves(&space.roles) => Err("Unsupported"),
                        Some(sink) => Ok(Limit::of(
                            &site,
                            sink,
                            &rule.budget,
                            effects,
                            space.payer.unattended,
                        )),
                    };
                    Ok(Route {
                        site,
                        sink,
                        service_id,
                        previous: previous.map(|p| p.sink),
                        open,
                        fuel: rule.budget.fuel,
                        clock: ProviderExpiry::clock(
                            &plan.queries[&rule.query].inputs,
                            policy.time,
                        ),
                    })
                };
                (id, route())
            })
            .collect();
        let askers = space.iter().flat_map(|space| {
            space.people.iter().map(move |&person| {
                let facts = sender_facts(Some(space.payer.space), &space.roles, person);
                (person, caller.clearance().knowing(facts))
            })
        });
        Self {
            time,
            askers: askers.collect(),
            payer: space.map(|space| space.payer),
            routes,
            classes: Classes::new(classes),
            sent: Default::default(),
            missing: Default::default(),
            waiting: Default::default(),
            waits: Cell::new(false),
            instance: policy.instance,
            unsent: effects.unsent().clone(),
            rates: effects.rates().clone(),
        }
    }

    /// Makes a request over the rate, or one that its rule could not make, read as
    /// pending from now on. A rule waits for it (VIEW-69), and an event made
    /// from a passing error would be permanent.
    pub(super) fn wait_for_requests(&self) {
        self.waits.set(true);
    }

    /// Returns the last second at which this projection names the same
    /// responses. A site at its rate limit accepts requests again after it.
    pub(crate) fn expiry(&self) -> ProviderExpiry {
        let mut expiry = ProviderExpiry::default();
        for route in self.routes.values().flatten() {
            expiry.include(route.clock);
            if let Some(period) = route.site.freshness_period_ms() {
                expiry.include(bucket_expiry(self.time as u64, period));
            }
            for limit in route.open.iter().flatten() {
                if self.sent(limit.what) >= limit.requests {
                    expiry.include(bucket_expiry(self.time as u64, limit.interval_ms));
                }
            }
        }
        expiry
    }

    pub(super) fn take_waiting(&self) -> BTreeSet<[u8; 32]> {
        self.waiting.take()
    }

    pub(crate) fn take_missing(&self) -> Vec<Missing> {
        self.missing.take().into_values().collect()
    }

    fn route(&self, rule: RuleId) -> Result<&Route, &'static str> {
        let route = self.routes.get(&rule).ok_or("Unsupported")?;
        route.as_ref().map_err(|error| *error)
    }

    fn sent(&self, what: Counted) -> u32 {
        let time = self.time as u64;
        let sent = |payer: Charge| self.rates.sent(what, payer.of(what), time);
        *self
            .sent
            .borrow_mut()
            .entry(what)
            .or_insert_with(|| self.payer.map_or(0, sent))
    }

    /// Counts one more request in the current interval of the person who asks.
    /// The error is the time at which the limits admit the next one.
    fn reserve(&self, limits: &[Limit]) -> Result<(), u64> {
        let full = limits
            .iter()
            .filter(|limit| self.sent(limit.what) >= limit.requests);
        if let Some(end) = full.map(|limit| limit.end(self.time as u64)).max() {
            return Err(end);
        }
        for limit in limits {
            *self.sent.borrow_mut().entry(limit.what).or_default() += 1;
        }
        Ok(())
    }

    /// What a page shows for a request over the rate. The limit for the day lasts
    /// long enough that a person has to know it.
    fn over(&self, limits: &[Limit]) -> Cow<'static, str> {
        let day = limits.iter().find(|limit| {
            matches!(limit.what, Counted::Day { .. }) && self.sent(limit.what) >= limit.requests
        });
        match day {
            Some(limit) => format!(
                "Budget: this space has used the {} paid requests that people can cause in a \
                 day. More are possible from 00:00 UTC.",
                limit.requests
            )
            .into(),
            None => "Budget".into(),
        }
    }
}

impl Requests {
    /// Returns the key of the response, and the first person whose access lets the
    /// request go to the service.
    fn ask(
        &self,
        rule: RuleId,
        request: &native::Request,
        labels: &mut LabelDictionary,
    ) -> Result<(DerivedRequestKey, PrincipalId), AskError> {
        let route = self.route(rule).map_err(AskError::Route)?;
        // A removed service has no audience. A reader can still see a stored
        // answer, and absent refuses to send a new request.
        let recipient = route
            .sink
            .as_ref()
            .map_or(Recipient::Service, |sink| sink.recipient);
        let mut denied = None;
        for (person, asking) in &self.askers {
            match labels
                .may_send(asking, &request.label, recipient)
                .map_err(AskError::Fault)?
            {
                Access::Allowed => {
                    let shape = labels.resolve(&request.label).map_err(AskError::Fault)?;
                    let class = self.classes.name(shape).ok_or(AskError::NoClass)?;
                    let key = request.key(&route.site, route.service_id, class, self.time as u64);
                    return Ok((key, *person));
                }
                Access::Refused(decision) => {
                    denied.get_or_insert(decision);
                }
            }
        }
        Err(denied.map_or(AskError::NoReader, AskError::Denied))
    }
}

enum AskError {
    Route(&'static str),
    NoReader,
    Denied(commonfabric_core_kernel::Denied),
    Fault(commonfabric_core_kernel::KernelFault),
    NoClass,
}

impl From<AskError> for super::event::Unprepared {
    fn from(error: AskError) -> Self {
        match error {
            AskError::Route(_) => ReasonClass::Unsupported(Unsupported::Service).into(),
            AskError::NoReader => ReasonClass::NotFound.into(),
            AskError::Denied(denied) => Refusal::Denied(denied).into(),
            AskError::Fault(fault) => Self::fault(fault),
            // No new time interval can give this space another class number.
            AskError::NoClass => crate::protocol::call::Reason::budget().into(),
        }
    }
}

impl Host for Requests {
    /// Whoever reads the answer has to be allowed to ask, so the person for whom
    /// the request counts is not needed here.
    fn key(
        &self,
        rule: RuleId,
        request: &native::Request,
        labels: &mut LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str> {
        self.ask(rule, request, labels)
            .map(|(key, _)| key)
            .map_err(|error| match error {
                AskError::Route(message) => message,
                AskError::NoReader | AskError::Denied(_) => "Denied",
                AskError::Fault(fault) => {
                    eprintln!("Cannot check the request label: {fault}");
                    "Unavailable"
                }
                AskError::NoClass => "Denied",
            })
    }

    fn previous_sink(&self, rule: RuleId) -> Option<[u8; 32]> {
        self.route(rule).ok()?.previous
    }

    fn absent(
        &self,
        asked: Asked,
        _: &World,
        labels: &LabelDictionary,
    ) -> Result<(), Cow<'static, str>> {
        let route = self.route(asked.rule)?;
        let limits = route.open.as_ref().map_err(|error| *error)?;
        // A stored answer takes precedence. Without one, a request that can
        // never fit needs neither a rate slot nor a remembered failure.
        if asked.fuel > route.fuel {
            if self.waits.get() {
                return Ok(());
            }
            crate::connectors::note("A page request exceeds the fuel of its rule".into());
            return Err("Unsent".into());
        }
        let over_rate = || match self.waits.get() {
            true => Ok(()),
            false => Err(self.over(limits)),
        };
        let label = labels
            .resolve(&asked.label)
            .ok()
            .and_then(super::bindings::portable)
            .ok_or("Denied")?;
        let response = *asked.response.as_bytes();
        let sent = if self.waits.get()
            || !self
                .unsent
                .contains(&self.instance, &(response, label.clone()))
        {
            Ok(())
        } else {
            Err("Unsent".into())
        };
        if let Some(missing) = self.missing.borrow().get(&asked.response) {
            return missing.held_until.map_or(sent, |_| over_rate());
        }
        if limits.iter().any(|limit| limit.requests == 0) {
            return Err(self.over(limits));
        }
        let admitted = self.reserve(limits);
        self.missing.borrow_mut().insert(
            asked.response,
            Missing {
                rule: asked.rule,
                response,
                rows: asked.rows,
                embedding: asked.embedding,
                label,
                held_until: admitted.err(),
            },
        );
        admitted.map_or_else(|_| over_rate(), |()| sent)
    }

    // A failed response gets no other answer.
    fn unsettled(&self, asked: Asked, pending: bool) {
        if pending {
            self.waiting.borrow_mut().insert(*asked.response.as_bytes());
        }
    }
}

#[test]
fn demand_expiry_includes_only_seconds_in_the_current_bucket() {
    assert_eq!(bucket_expiry(12_000, 10_000).0, Some(19));
    assert_eq!(bucket_expiry(20_000, 10_000).0, Some(29));
    assert_eq!(bucket_expiry(3_000, 2_250).0, Some(4));
    assert_eq!(bucket_expiry(3_000, 250).0, Some(3));
}
