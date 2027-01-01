//! Executes one instance's demand rule against the sequencer and the durable
//! outbox. Consumers are live subscriptions. Request and response rows survive
//! the lifetime of those subscriptions.

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
};

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::{Cause, Derivation, IdentityKey, SiteId, SpaceIdentity, mint},
    plan::{
        Bytes, Constant, EffectId, FieldId, Literal, MIN_PERIOD_SECONDS, Operation, Operator,
        QueryArgument, QueryId, RelationId, RelationSource, RuleBudget, RuleId, RuleTrigger,
    },
};
use commonfabric_core_kernel::{Atom, Clearance, FactoredLabel, IntegrityAtom, LabelDictionary};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Error, Result, Row, RowLabels},
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    log::EventOutcome,
    outbox::Outbox,
    schema::{RelationKey, Value},
    sequencer::{
        BatchLimits, BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, Sequencer,
    },
};

use super::{
    Failure, OutboxCheck, OutboxRequest, OutboxResponse, RequestId, Senders, SinkId, State,
    current_labels, idempotency_key,
};
use crate::roles::Payer;
use crate::{
    Datum, VerifiedPlan,
    demand::Consumer,
    eval::{EvalCounters, Evaluator},
    runtime::Read,
};

/// Canonical binding parameters for the runtime's embedding read.
pub fn embedding_parameters(model: [u8; 32], dimension: usize) -> Vec<u8> {
    [&model[..], &(dimension as u64).to_be_bytes()].concat()
}

/// A demand rule pays for one response row and each byte of the request.
pub fn request_fuel(payload: &[u8]) -> u64 {
    1 + payload.len() as u64
}

/// The binding includes canonical model parameters, including vector dimension.
/// Length framing separates the parameters from the connector's payload.
pub fn request_digest(sink: SinkId, parameters: &[u8], payload: &[u8]) -> [u8; 32] {
    content_hash(
        &[
            &sink[..],
            &(parameters.len() as u64).to_be_bytes(),
            parameters,
            payload,
        ]
        .concat(),
    )
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DerivedRequestKey {
    pub instance: [u8; 32],
    pub call_site: SiteId,
    pub digest: [u8; 32],
    pub label_class: LabelClassId,
    pub freshness_bucket: u64,
}

impl DerivedRequestKey {
    /// Names the response that the same request stored under another sink.
    pub fn with_sink(self, sink: SinkId, key: &[u8], payload: &[u8]) -> Self {
        Self {
            digest: request_digest(sink, key, payload),
            ..self
        }
    }

    pub fn row_id(&self, space: &SpaceIdentity) -> [u8; 32] {
        *mint(
            space,
            &Cause::Derived {
                site: self.call_site,
                from: Derivation::Group(IdentityKey::Tuple(&[
                    IdentityKey::Bytes(&self.instance),
                    IdentityKey::Bytes(&self.digest),
                    IdentityKey::Integer(self.label_class.into()),
                    IdentityKey::Bytes(&self.freshness_bucket.to_be_bytes()),
                ])),
            },
        )
        .as_bytes()
    }
}

/// Why a value from the service cannot settle the row.
#[derive(Clone, Copy, Debug)]
pub enum LostAnswer {
    Expired,
    Unknown,
}

impl LostAnswer {
    pub fn response(self) -> OutboxResponse {
        match self {
            Self::Expired => OutboxResponse::Error(Failure::Expired),
            Self::Unknown => OutboxResponse::Unknown,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DerivedFailure {
    Budget,
    Unknown,
    Sink(Failure),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DerivedState {
    Pending {
        request_id: RequestId,
        started_at_ms: i64,
    },
    Ready {
        payload_bytes: Vec<u8>,
        response_label: FactoredLabel,
        received_at_ms: i64,
    },
    Failed {
        failure: DerivedFailure,
        received_at_ms: i64,
    },
}

/// Who asks for a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Asking {
    /// The person whose access decides what the request can carry.
    pub person: PrincipalId,

    /// For whom the request counts. This is another person if an event of theirs
    /// started the rule that asks.
    pub payer: Payer,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub sink_id: SinkId,
    pub parameters: Vec<u8>,
    pub allow_demand: bool,
    pub expires_at_ms: i64,
    pub debounce_ms: u64,
    pub max_requests: u32,
    pub charge_per_request: u64,
    pub charge_limit: u64,
    pub interval_ms: NonZeroU64,
}

/// A compiler-generated rule installed for one instance.
#[derive(Clone, Debug)]
pub struct Site {
    pub instance: [u8; 32],
    pub call_site: SiteId,
    pub relation: RelationKey,
    pub receiver: u32,
    pub handler: u32,
    plan_hash: [u8; 32],
    query: QueryId,
    budget: RuleBudget,
    sink: String,
    /// The freshness interval that the plan states. An installed plan can state
    /// less than a minute. [`Self::freshness_period_ms`] applies the minimum.
    pub freshness_interval_ms: Option<NonZeroU64>,
}

impl Site {
    pub fn target(&self) -> EventTarget {
        EventTarget {
            instance: self.instance,
            handler: self.handler,
            owning_row: None,
        }
    }

    /// Returns the length of a freshness bucket in milliseconds, or nothing for
    /// a request without a freshness interval (EFFECT-27).
    pub fn freshness_period_ms(&self) -> Option<u64> {
        let interval = self.freshness_interval_ms?;
        Some(interval.get().max(MIN_PERIOD_SECONDS * 1000))
    }

    /// Returns the freshness bucket of a request key at `time_ms`.
    pub fn freshness_bucket(&self, time_ms: u64) -> u64 {
        self.freshness_period_ms()
            .map_or(0, |period| time_ms / period)
    }

    /// Finds the site whose requests this handler answers.
    pub fn answered_by(plan: &VerifiedPlan<'_>, instance: [u8; 32], receiver: u32) -> Option<Self> {
        let p = plan.executable();
        p.rules.keys().find_map(|&rule| {
            let def = p.effects.get(&EffectId(rule.0))?;
            let sink = std::str::from_utf8(def.sink.index_key()).ok()?;
            (def.receiver.0 == receiver)
                .then(|| Self::from_plan(plan, instance, rule, sink).ok())
                .flatten()
        })
    }

    /// Resolves the compiler's linked rule, effect and stored input. Demand
    /// permission and repeatability are checked again against the live binding.
    pub fn from_plan(
        plan: &VerifiedPlan<'_>,
        instance: [u8; 32],
        rule: RuleId,
        sink: &str,
    ) -> Result<Self> {
        let invalid = || Error::Format("Invalid derived request rule");
        let p = plan.executable();
        let relation = RelationId(rule.0);
        let effect = EffectId(rule.0);
        let def = p.effects.get(&effect).ok_or_else(invalid)?;
        let rule = p.rules.get(&rule).ok_or_else(invalid)?;
        let rows = p.relations.get(&relation).ok_or_else(invalid)?;
        let RuleTrigger::Demand { view } = rule.trigger else {
            return Err(invalid());
        };
        let dispatch = &p.functions[p.handlers[&rule.handler].function.0 as usize].body;
        if !def.repeatable
            || def.sink.index_key() != sink.as_bytes()
            || rows.source != RelationSource::Stored
            || rows.row_type != def.response
            || p.views[&view].query != rule.query
            || !matches!(dispatch.instructions.as_slice(), [i]
                if matches!(i.operation, Operation::Enqueue { effect: e, .. } if e == effect))
        {
            return Err(invalid());
        }
        // The payload is computed after the scans of the lists that it reads.
        let node = p.queries[&rule.query].nodes.last().ok_or_else(invalid)?;
        let Operator::ApplyWithArguments {
            site, arguments, ..
        } = &node.operator
        else {
            return Err(invalid());
        };
        let Some(QueryArgument::Constant { id }) = arguments.last() else {
            return Err(invalid());
        };
        let Constant::Value {
            value: Literal::Int { value },
            ..
        } = p.constants[id.0 as usize]
        else {
            return Err(invalid());
        };
        Ok(Self {
            instance,
            call_site: *site,
            relation: RelationKey {
                lineage: p.header.lineage,
                relation,
            },
            receiver: def.receiver.0,
            handler: rule.handler.0,
            plan_hash: plan.hash().0,
            query: rule.query,
            budget: rule.budget.clone(),
            sink: sink.into(),
            freshness_interval_ms: NonZeroU64::new(value.try_into().map_err(|_| invalid())?),
        })
    }
}

struct Input {
    asking: Asking,
    class: LabelClassId,
    payload: Vec<u8>,
    digest: [u8; 32],
    changed: u64,
    fuel: u64,
}

#[derive(Clone, Copy, Default)]
struct Usage {
    interval: u64,
    requests: u32,
    fuel: u64,
}

/// A consumer can contribute multiple rows at one site. Each row follows its
/// own current digest, even when another consumer retains the old digest.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Demand {
    pub consumer: Consumer,
    pub row: [u8; 32],
}

pub struct DerivedRequests {
    site: Site,
    binding: Binding,
    inputs: BTreeMap<Demand, Input>,
    previous: BTreeSet<DerivedRequestKey>,
    usage: BTreeMap<Payer, Usage>,
    errors: BTreeMap<DerivedRequestKey, (DerivedFailure, i64)>,
}

// A browser presents both user facts for its subject. Other conditions, such as
// expiry, can restrict access without naming another reader. A clause with a space
// or an unknown atom may admit others, and so may a release rule, whoever the
// clauses name.
fn sole_reader(label: &FactoredLabel) -> Option<&str> {
    if !label.exchange_units().is_empty() {
        return None;
    }
    let mut audiences = label.confidentiality().iter().filter_map(|clause| {
        if clause
            .iter()
            .any(|atom| matches!(atom, Atom::Space(_) | Atom::Unknown(_)))
        {
            return None;
        }
        let users: BTreeSet<_> = clause
            .iter()
            .filter_map(|atom| match atom {
                Atom::User(name) | Atom::DisplayableToUser(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        (!users.is_empty()).then_some(users)
    });
    let mut common = audiences.next()?;
    for users in audiences {
        common.retain(|name| users.contains(name));
    }
    if common.len() == 1 {
        common.pop_first()
    } else {
        None
    }
}

#[test]
fn private_audience_counts_only_users_common_to_every_roster() {
    let alice = Atom::User("Alice".into());
    let bob = Atom::User("Bob".into());
    let mut label = commonfabric_core_kernel::Label::default();
    let sole = |label: &commonfabric_core_kernel::Label| {
        let label = FactoredLabel::try_from(label.clone()).unwrap();
        sole_reader(&label).map(str::to_owned)
    };
    assert_eq!(sole(&label), None);
    label
        .confidentiality
        .push(vec![alice.clone(), Atom::Space([1; 32])]);
    assert_eq!(sole(&label), None);
    label.confidentiality.push(vec![alice.clone(), bob.clone()]);
    assert_eq!(sole(&label), None);
    label
        .confidentiality
        .push(vec![alice.clone(), Atom::DisplayableToUser("Bob".into())]);
    assert_eq!(sole(&label), None);
    label
        .confidentiality
        .push(vec![alice.clone(), Atom::Service("model".into())]);
    assert_eq!(sole(&label).as_deref(), Some("Alice"));
    label.confidentiality.push(vec![bob]);
    assert_eq!(sole(&label), None);
}

fn labels(class: LabelClassId) -> RowLabels {
    RowLabels {
        derived: class,
        existence: class,
        integrity: class,
        ..Default::default()
    }
}

fn invalid_row() -> Error {
    Error::Format("Invalid derived response row")
}

fn resolve(labels: &LabelStore, class: LabelClassId) -> Result<&FactoredLabel> {
    let label = labels.label(class).ok_or_else(invalid_row)?;
    labels
        .dictionary()
        .resolve(label)
        .map_err(|_| invalid_row())
}

fn number(row: &Row, field: u32) -> Result<i64> {
    match row.fields.get(&field) {
        Some(Value::Int(n)) => Ok(*n),
        _ => Err(invalid_row()),
    }
}

fn request_id(row: &Row) -> Result<RequestId> {
    let Some(Value::Bytes(bytes)) = row.fields.get(&5) else {
        return Err(invalid_row());
    };
    bytes.as_slice().try_into().map_err(|_| invalid_row())
}

impl DerivedRequests {
    pub fn new(site: Site, binding: Binding) -> Self {
        Self {
            site,
            binding,
            inputs: Default::default(),
            previous: Default::default(),
            usage: Default::default(),
            errors: Default::default(),
        }
    }

    /// Evaluates the compiled request projection for an authenticated
    /// embedding read. The query receives the binding-dependent digest only
    /// after the evaluator has labeled the payload and its control flow.
    pub fn demand_from_read(
        &mut self,
        demand: Demand,
        asking: Asking,
        read: Read,
        evaluator: &Evaluator<'_>,
        labels: &mut LabelDictionary,
        classes: &LabelStore,
    ) -> Result<()> {
        let Read::Embedding {
            sink,
            model,
            dimension,
            text,
        } = read
        else {
            return Err(invalid_row());
        };
        let crate::Value::Text(value) = &*text.value else {
            return Err(invalid_row());
        };
        if evaluator.plan().hash().0 != self.site.plan_hash
            || self.site.sink != sink
            || dimension == 0
            || self.binding.parameters != embedding_parameters(model, dimension)
        {
            return Err(Error::Format("Embedding binding does not match request"));
        }
        let source = text.label.clone();
        let bytes = value.index_key().to_vec();
        let digest = request_digest(self.binding.sink_id, &self.binding.parameters, &bytes);
        let hash = Datum::new(
            crate::Value::Bytes(Bytes(digest.to_vec())),
            text.label.clone(),
        );
        let mut work = EvalCounters::default();
        let output = evaluator
            .query(
                self.site.query,
                &[text, hash],
                labels,
                self.site.budget.fuel,
                &mut work,
            )
            .map_err(|_| Error::Format("Derived request projection refused"))?;
        let [row] = output.rows.as_slice() else {
            return Err(invalid_row());
        };
        let field = |id| row.field(FieldId(id)).map_err(|_| invalid_row());
        if !matches!(&*field(0)?.value,crate::Value::Text(v) if v.index_key()==bytes)
            || !matches!(&*field(1)?.value,crate::Value::Bytes(v) if v.0==digest)
        {
            return Err(invalid_row());
        }
        let joined = labels
            .join_ids(&source, &row.record.label)
            .and_then(|label| labels.join_ids(&label, &output.existence))
            .map_err(|_| invalid_row())?;
        let label = labels.resolve(&joined).map_err(|_| invalid_row())?;
        let class = classes.find_class(label).ok_or_else(invalid_row)?;
        let now_ms = evaluator
            .session
            .event_time()
            .try_into()
            .map_err(|_| invalid_row())?;
        self.track(
            demand,
            Input {
                asking,
                class,
                payload: bytes,
                digest,
                changed: now_ms,
                fuel: work.fuel_used,
            },
        );
        Ok(())
    }

    /// Supplies the canonical payload and its authenticated class, including
    /// the branch that selected the request.
    pub fn demand(
        &mut self,
        demand: Demand,
        asking: Asking,
        class: LabelClassId,
        payload: Vec<u8>,
        now_ms: u64,
    ) {
        let digest = request_digest(self.binding.sink_id, &self.binding.parameters, &payload);
        self.demand_answer(demand, asking, (class, digest), payload, now_ms);
    }

    /// As [`Self::demand`], with a digest that can also cover a key that the
    /// destination does not get.
    pub fn demand_answer(
        &mut self,
        demand: Demand,
        asking: Asking,
        (class, digest): (LabelClassId, [u8; 32]),
        payload: Vec<u8>,
        now_ms: u64,
    ) {
        let fuel = request_fuel(&payload);
        self.track(
            demand,
            Input {
                asking,
                class,
                payload,
                digest,
                changed: now_ms,
                fuel,
            },
        );
    }

    fn track(&mut self, demand: Demand, input: Input) {
        if self.inputs.get(&demand).is_some_and(|v| {
            v.class == input.class && v.digest == input.digest && v.asking == input.asking
        }) {
            return;
        }
        self.inputs.insert(demand, input);
    }

    pub fn release(&mut self, demand: Demand) {
        self.inputs.remove(&demand);
    }

    /// Releases the demands of `consumer` for every row outside `rows`. The
    /// result says whether there was one. The next firing cancels a request
    /// that nothing demands anymore.
    pub fn retain(&mut self, consumer: Consumer, rows: &BTreeSet<[u8; 32]>) -> bool {
        let demands = self.inputs.len();
        self.inputs
            .retain(|demand, _| demand.consumer != consumer || rows.contains(&demand.row));
        self.inputs.len() < demands
    }

    fn key(&self, input: &Input, now: u64) -> DerivedRequestKey {
        DerivedRequestKey {
            instance: self.site.instance,
            call_site: self.site.call_site,
            digest: input.digest,
            label_class: input.class,
            freshness_bucket: self.site.freshness_bucket(now),
        }
    }

    /// Computes the key on every read, including between a clock tick and
    /// the next firing. A missing row and a pending row both mean waiting.
    pub fn read(
        &self,
        outbox: &Outbox,
        demand: Demand,
        class: LabelClassId,
        clearance: &Clearance,
        now_ms: u64,
    ) -> Result<Option<DerivedState>> {
        let Some(input) = self.inputs.get(&demand).filter(|v| v.class == class) else {
            return Ok(None);
        };
        let key = self.key(input, now_ms);
        let store = outbox.store();
        let labels = current_labels(store)?;
        if !clearance.allows(resolve(&labels, class)?) {
            return Ok(None);
        }
        let id = key.row_id(&store.space_identity()?);
        let Some(row) = store.reader()?.read(|s| s.get(self.site.relation, &id))? else {
            return Ok(self
                .errors
                .get(&key)
                .map(|(failure, time)| DerivedState::Failed {
                    failure: failure.clone(),
                    received_at_ms: *time,
                }));
        };
        let response_label = resolve(&labels, row.labels.derived)?.clone();
        if !clearance.allows(&response_label) {
            return Ok(None);
        }
        let state = match number(&row, 8)? {
            0 => DerivedState::Pending {
                request_id: request_id(&row)?,
                started_at_ms: number(&row, 6)?,
            },
            1 => {
                let Some(Value::Bytes(payload_bytes)) = row.fields.get(&10) else {
                    return Err(invalid_row());
                };
                DerivedState::Ready {
                    payload_bytes: payload_bytes.clone(),
                    response_label,
                    received_at_ms: number(&row, 9)?,
                }
            }
            2 => {
                let failure = match outbox
                    .response(request_id(&row)?)?
                    .ok_or_else(invalid_row)?
                    .response
                {
                    OutboxResponse::Error(f) => DerivedFailure::Sink(f),
                    OutboxResponse::Unknown => DerivedFailure::Unknown,
                    // The row got an error in place of the value.
                    OutboxResponse::Ok(_) => match row.fields.get(&10) {
                        Some(Value::Bytes(error)) if error == b"Unknown" => DerivedFailure::Unknown,
                        _ => DerivedFailure::Sink(Failure::Expired),
                    },
                };
                DerivedState::Failed {
                    failure,
                    received_at_ms: number(&row, 9)?,
                }
            }
            _ => return Err(invalid_row()),
        };
        Ok(Some(state))
    }

    /// Runs on demand changes and clock ticks. A single event covers all
    /// rows at the site. Only accepted overlays consume the rate budget.
    pub fn fire(
        &mut self,
        outbox: &mut Outbox,
        check: &OutboxCheck<'_>,
        mut event: QueuedEvent,
    ) -> Result<BatchReport> {
        if event.plan_hash != self.site.plan_hash || event.target != self.site.target().encode() {
            return Err(Error::Format("Invalid derived rule event"));
        }
        let time = event.admitted_at_ms;
        let now = u64::try_from(time).map_err(|_| Error::Format("Negative request time"))?;
        let space = outbox.store().space_identity()?;
        let mut current = BTreeMap::<_, Vec<_>>::new();
        for input in self.inputs.values() {
            current.entry(self.key(input, now)).or_default().push(input);
        }
        for asked in current.values_mut() {
            asked.sort_by_key(|input| input.changed);
        }
        let keys = current.keys().copied().collect();
        let relation = self.site.relation;
        let indexes = outbox.store().indexes(relation)?;
        let mut deletes = vec![];
        for key in self.previous.difference(&keys) {
            let id = key.row_id(&space);
            if let Some(row) = outbox.store().reader()?.read(|s| s.get(relation, &id))?
                && number(&row, 8)? == 0
                && let Some(request) = outbox.request(request_id(&row)?)?
                && request.state == State::Pending
                && request.attempt == 0
            {
                outbox.settle(&request, OutboxResponse::Error(Failure::Canceled))?;
                deletes.push((relation, id));
            }
        }
        let binding = &self.binding;
        let mut senders = Senders::new(check.sinks, outbox.store())?;
        let sink = senders.sink(&binding.sink_id).filter(|s| {
            s.repeatable
                && binding.allow_demand
                && !s.integrity.iter().any(IntegrityAtom::is_of_one_value)
        });
        let mut errors = BTreeMap::new();
        let budget = &self.site.budget;
        let interval = now
            / binding
                .interval_ms
                .get()
                .max(budget.interval_seconds.saturating_mul(1000));
        let mut charges = BTreeMap::<Payer, Usage>::new();
        // A standing rule can create several readers' partitions in one batch.
        // Resolve each class once so the row issuer and durable owner agree.
        let mut partitions = BTreeMap::new();
        let mut partition_principals = BTreeMap::new();
        for class in current
            .keys()
            .map(|key| key.label_class)
            .collect::<BTreeSet<_>>()
        {
            let Ok(source) = resolve(&senders.labels, class) else {
                continue;
            };
            let Some(reader) = sole_reader(source) else {
                partitions.insert(class, (0, None));
                continue;
            };
            let Ok(reader) = reader.parse::<MlDsa65Did>() else {
                continue;
            };
            let issuer = reader.digest();
            let partition = u32::from_le_bytes(issuer[..4].try_into().unwrap()).max(1);
            if partition_principals
                .insert(partition, issuer)
                .is_some_and(|owner| owner != issuer)
            {
                return Err(Error::Format("Conflicting derived partition owners"));
            }
            partitions.insert(class, (partition, Some(issuer)));
        }
        // Several people can ask for the same request. Each of them may send it or not.
        for (key, asked) in &mut current {
            let label = senders.labels.label(key.label_class).cloned();
            asked.retain(|input| {
                let allowed = sink.zip(label.as_ref());
                allowed.is_some_and(|(sink, label)| {
                    let person = input.asking.person;
                    senders.admits(person, super::Role::Reader)
                        && senders.may_send(sink, person, label, time)
                })
            });
        }
        let mut seq = Sequencer::open(outbox.store_mut(), BatchLimits::default())?;
        let coarse_time_ms = time.max(seq.coarse_time_ms());
        event.admitted_at_ms = coarse_time_ms;
        let report = check.submit(
            &mut seq,
            vec![event],
            BatchOptions {
                coarse_time_ms,
                partition_principals,
                ..Default::default()
            },
            |event, view| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.deletes = std::mem::take(&mut deletes);
                let mut requests = vec![];
                for (&key, asked) in &current {
                    let id = key.row_id(&space);
                    if view.get(relation, &id)?.is_some() {
                        continue;
                    }
                    let (Some(first), Some(&(partition, issuer))) =
                        (asked.first(), partitions.get(&key.label_class))
                    else {
                        errors.insert(key, DerivedFailure::Sink(Failure::Denied));
                        continue;
                    };
                    if now.saturating_sub(first.changed) < binding.debounce_ms {
                        continue;
                    }
                    let within = |input: &&&Input| {
                        let used = charges.entry(input.asking.payer).or_insert_with(|| {
                            self.usage
                                .get(&input.asking.payer)
                                .filter(|v| v.interval == interval)
                                .copied()
                                .unwrap_or(Usage {
                                    interval,
                                    ..Default::default()
                                })
                        });
                        let cost = binding
                            .charge_per_request
                            .checked_mul(u64::from(used.requests) + 1);
                        let fits = used.requests < binding.max_requests.min(budget.effects)
                            && input.fuel <= budget.fuel - used.fuel
                            && cost.is_some_and(|cost| cost <= binding.charge_limit);
                        if fits {
                            used.requests += 1;
                            used.fuel += input.fuel;
                        }
                        fits
                    };
                    let Some(input) = asked.iter().find(within) else {
                        errors.insert(key, DerivedFailure::Budget);
                        continue;
                    };
                    let ordinal = requests.len() as u64;
                    let request = idempotency_key(&space, event.ingress, key.call_site, ordinal);
                    overlay.upserts.push((
                        relation,
                        Row {
                            id,
                            owner: key.instance,
                            partition,
                            issuer,
                            labels: labels(input.class),
                            expiry: None,
                            version: 0,
                            occurrence: None,
                            fields: BTreeMap::from([
                                (0, Value::Bytes(key.instance.to_vec())),
                                (1, Value::Bytes(key.call_site.0.to_vec())),
                                (2, Value::Bytes(key.digest.to_vec())),
                                (3, Value::Int(input.class.into())),
                                (4, Value::Int(key.freshness_bucket as i64)),
                                (5, Value::Bytes(request.to_vec())),
                                (6, Value::Int(time)),
                                // For whom the request counts. No view shows it.
                                (7, Value::Bytes(input.asking.payer.id().to_vec())),
                                (8, Value::Int(0)),
                            ]),
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: indexes.iter().map(|&i| (i, input.class)).collect(),
                        },
                    ));
                    requests.push(OutboxRequest {
                        sink_id: binding.sink_id,
                        person: input.asking.person,
                        site: key.call_site,
                        ordinal,
                        payload_bytes: input.payload.clone(),
                        // The row's key has the digest, which covers it.
                        replay_key: Vec::new(),
                        request_label: input.class,
                        expires_at_ms: binding.expires_at_ms,
                        response_role: None,
                        response_plan: None,
                        response_target: EventTarget {
                            instance: key.instance,
                            handler: self.site.receiver,
                            owning_row: Some(id),
                        },
                    });
                }
                Ok((overlay, requests))
            },
        )?;
        if report.accepted == 1 {
            self.previous = keys;
            self.usage.extend(charges);
        } else {
            for &key in current.keys() {
                errors.insert(key, DerivedFailure::Sink(Failure::Denied));
            }
        }
        self.errors = errors
            .into_iter()
            .map(|(key, failure)| (key, (failure, time)))
            .collect();
        Ok(report)
    }

    /// A refused request has no outbox entry or response row.
    pub fn refusal(&self, key: &DerivedRequestKey) -> Option<&DerivedFailure> {
        self.errors.get(key).map(|e| &e.0)
    }

    /// Consumes an answer of this binding's sink, as [`Site::receive`] does.
    pub fn receive(&self, outbox: &mut Outbox, event: QueuedEvent) -> Result<BatchReport> {
        let request = outbox
            .response_for_ingress(event.ingress)?
            .map(|response| outbox.request(response.request_id))
            .transpose()?
            .flatten();
        if request.is_none_or(|request| request.sink_id != self.binding.sink_id) {
            return Err(invalid_row());
        }
        self.site.receive(outbox, event, &[], None)
    }
}

impl Site {
    /// Consumes the dispatcher's logged response by ingress. A late response
    /// can settle only the row that still names its request ID. The row gets the
    /// answer also after the service is gone, or after the person for whom the
    /// request was sent has lost their role.
    ///
    /// Queue dependent rules in the response batch only when the request
    /// still owns the pending row. If the host cannot use a value, it passes
    /// the error that the row gets `instead`. A failure stays the failure it
    /// is.
    pub fn receive(
        &self,
        outbox: &mut Outbox,
        mut event: QueuedEvent,
        firings: &[commonfabric_core_store::sequencer::RuleFiring],
        instead: Option<LostAnswer>,
    ) -> Result<BatchReport> {
        let mut response = outbox
            .response_for_ingress(event.ingress)?
            .ok_or_else(invalid_row)?;
        let request = outbox
            .request(response.request_id)?
            .ok_or_else(invalid_row)?;
        let id = request.binding.owning_row.ok_or_else(invalid_row)?;
        let target = EventTarget {
            instance: self.instance,
            handler: self.receiver,
            owning_row: Some(id),
        };
        if event.plan_hash != self.plan_hash
            || event.target != target.encode()
            || request.binding.instance != target.instance
            || request.binding.handler != target.handler
            || request.principal.0 != event.principal
        {
            return Err(invalid_row());
        }
        // Replay needs the answer that settled the row, with the service's label.
        if matches!(response.response, OutboxResponse::Ok(_))
            && let Some(error) = instead
        {
            response.response = error.response();
        }
        event.arguments = vec![response.argument()?];
        let answer = &response.response;
        let time = event.admitted_at_ms;
        let relation = self.relation;
        let mut seq = Sequencer::open(outbox.store_mut(), BatchLimits::default())?;
        let coarse_time_ms = time.max(seq.coarse_time_ms());
        event.admitted_at_ms = coarse_time_ms;
        seq.submit(
            vec![event],
            &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                if let Some(mut row) = view.get(relation, &id)?
                    && request_id(&row)? == response.request_id
                    && number(&row, 8)? == 0
                {
                    overlay.rule_firings.extend_from_slice(firings);
                    // Cancellation is logged before the demand turn deletes
                    // the pending row. Finish the deletion after a restart
                    // or a refusal of the replacement request.
                    if *answer == OutboxResponse::Error(Failure::Canceled) {
                        overlay.deletes.push((relation, id));
                        return Ok(overlay);
                    }
                    row.labels = labels(response.label);
                    for class in row.visibility.values_mut() {
                        *class = response.label;
                    }
                    let state = if let OutboxResponse::Ok(payload) = answer {
                        row.fields.insert(10, Value::Bytes(payload.clone()));
                        1
                    } else {
                        let error = match answer {
                            OutboxResponse::Error(f) => format!("{f:?}"),
                            OutboxResponse::Unknown => "Unknown".into(),
                            _ => return Err(invalid_row()),
                        };
                        row.fields.insert(10, Value::Bytes(error.into_bytes()));
                        2
                    };
                    row.fields.insert(8, Value::Int(state));
                    row.fields.insert(9, Value::Int(time));
                    overlay.upserts.push((relation, row));
                }
                Ok(overlay)
            },
            BatchOptions {
                coarse_time_ms,
                ..Default::default()
            },
        )
    }
}
