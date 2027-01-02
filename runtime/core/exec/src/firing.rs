//! Who the events of `once` and `agent` run as, and what each costs and records.
//! The server and the pattern test runner host their rules and share this code.
use crate::{
    Refusal, World,
    outbox::native,
    runtime::{Datum, Run, Value},
};
use commonfabric_core_ir::agent::AgentFailure;
use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldId, RelationId, RuleBudget, RuleId, RulePrincipal, Scope, Text, TypeDef,
    TypeId,
};
use commonfabric_core_kernel::{
    Atom, FactoredLabel, KernelFault, Label, LabelDictionary, TimedLabel,
};
use commonfabric_core_store::{
    binding::{Row, RowLabels},
    outbox::{Failure, OutboxResponse},
    schema::{Index, RelationKey, Value as Stored, outcome::ReasonClass},
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
};

/// How many firings may follow one another from one commit or response (VIEW-70).
/// The next one is refused and recorded.
pub const HOP_LIMIT: u32 = 32;

/// The passes in which the rules run after a commit, a response or a wait. A
/// pass sends the events that the one before it caused. An event has the depth
/// of the pass that first found it. It keeps that depth while it is held, and
/// the pass of that depth sends it, so holding an event does not start its
/// chain again.
pub struct Passes {
    depth: u32,
    last: u32,
    fired: bool,
    /// The least depth of the events left to a later pass.
    left: Option<u32>,
    /// The markers of the events that no pass of this retry sends.
    excluded: BTreeSet<[u8; 32]>,
}

impl Passes {
    /// A call whose event depends on a refusal is sent as well, so refusals can
    /// follow one another past the limit. A refusal writes only its own call's
    /// value, and no call depends on its own value, so there are at most as
    /// many as rules.
    pub fn new(plan: &ExecutablePlan) -> Self {
        Self {
            depth: 1,
            last: HOP_LIMIT + writer_rules(plan).count() as u32,
            fired: false,
            left: None,
            excluded: Default::default(),
        }
    }

    /// The passes after a change that a chain of `depth` firings in other spaces
    /// caused.
    pub fn after(plan: &ExecutablePlan, depth: u32) -> Self {
        let first = Self::new(plan);
        Self {
            depth: first.depth + depth,
            last: first.last.max(first.last - HOP_LIMIT + depth),
            ..first
        }
    }

    /// The passes of a retry, which sends the events that a commit left held
    /// and what they cause. A held event has a depth of at least one, so the
    /// pass before that sends nothing. It only finds the other events.
    pub fn retry(plan: &ExecutablePlan) -> Self {
        Self {
            depth: 0,
            ..Self::new(plan)
        }
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// Whether a retry leaves an event to the next commit or read. `held` says
    /// whether the retry is for this event. Another event that was there before
    /// the retry sent anything is not part of a chain that the retry continues,
    /// so no pass sends it. One that only a later pass finds follows from the
    /// events that were sent.
    pub fn excludes(&mut self, marker: [u8; 32], held: bool) -> bool {
        if self.depth == 0 && !held {
            self.excluded.insert(marker);
        }
        !held && self.excluded.contains(&marker)
    }

    /// Whether a later pass sends an event that was first found at `depth`.
    pub fn leaves(&mut self, depth: u32) -> bool {
        let later = depth > self.depth;
        if later {
            self.left = self.left.into_iter().chain([depth]).min();
        }
        later
    }

    /// Records that an event of this pass changed something.
    pub fn fired(&mut self) {
        self.fired = true;
    }

    /// Moves to the next pass, or returns false where none is left.
    pub fn advance(&mut self) -> bool {
        let left = self.left.take();
        let next = if std::mem::take(&mut self.fired) {
            Some(self.depth + 1)
        } else {
            left
        };
        self.depth = next.unwrap_or(self.last + 1);
        self.depth <= self.last
    }
}

fn writer_rules(plan: &ExecutablePlan) -> impl Iterator<Item = RuleId> {
    let rules = plan.rules.iter();
    rules.filter_map(|(&id, rule)| {
        matches!(rule.principal, RulePrincipal::Writer { .. }).then_some(id)
    })
}

/// The markers to delete with the rows `deleted`, which the calls inside
/// them recorded.
pub fn owned_markers<E>(
    plan: &ExecutablePlan,
    deleted: &BTreeSet<[u8; 32]>,
    mut scan: impl FnMut(RelationKey) -> Result<Vec<Row>, E>,
) -> Result<Vec<(RelationKey, [u8; 32])>, E> {
    let mut markers = vec![];
    if deleted.is_empty() {
        return Ok(markers);
    }
    for rule in writer_rules(plan) {
        let relation = RelationKey {
            lineage: plan.header.lineage,
            relation: RelationId(rule.0),
        };
        markers.extend(
            scan(relation)?
                .into_iter()
                .filter(|marker| deleted.contains(&marker.owner))
                .map(|marker| (relation, marker.id)),
        );
    }
    Ok(markers)
}

/// What the handlers of an event used. A refusal of the event can depend on all of
/// it, so the error that the call reads carries its label (LABEL-32).
#[derive(Default)]
pub struct Used {
    /// The handlers that have run, and what chose the instances that they call.
    known: RefCell<FactoredLabel>,
    /// Whether a handler's inputs were read, and it has not run yet.
    reading: Cell<bool>,
    /// Whether a handler ran, and no label states what it used. A later handler does
    /// not change that.
    unlabeled: Cell<bool>,
}

impl Used {
    /// For an event whose run left no record of what it used.
    pub fn unknown() -> Self {
        let used = Self::default();
        used.begin();
        used
    }

    /// The host is about to read the inputs of the next handler.
    pub fn begin(&self) {
        self.reading.set(true);
    }

    /// Adds something that decides whether the event is refused.
    pub fn add(&self, label: &FactoredLabel) {
        let all = self.known.borrow().join(label);
        self.known.replace(all);
    }

    pub(crate) fn record(&self, run: &Run, labels: &mut LabelDictionary) {
        let result = match &run.result {
            Ok(value) => native::disclosure(value, labels),
            Err(error) => Some(error.label.clone()),
        };
        let used = result.and_then(|mut label| {
            for part in [&run.branch_label, &run.fuel_label] {
                label = labels.join_ids(&label, part).ok()?;
            }
            labels.resolve(&label).ok().cloned()
        });
        self.reading.set(false);
        match used {
            Some(used) => self.add(&used),
            None => self.unlabeled.set(true),
        }
    }

    /// The label of a refusal of an event with this trigger. Where the label
    /// of what was used is not known, only `actor`, whose event it is, may
    /// read the refusal.
    pub fn refusal(
        &self,
        trigger: &FactoredLabel,
        actor: String,
    ) -> Result<FactoredLabel, KernelFault> {
        let used = trigger.join(&self.known.borrow());
        if !self.reading.get() && !self.unlabeled.get() {
            return Ok(used);
        }
        let own = Label {
            confidentiality: vec![vec![Atom::User(actor)]],
            integrity: vec![],
        };
        Ok(used.join(&FactoredLabel::new(own, vec![])?))
    }
}

/// The events that a rule may send in one interval for each label class of
/// its trigger (VIEW-69). A refused event uses the allowance as well.
#[derive(Clone, Copy, Debug)]
pub struct Allowance {
    events: u32,
    interval_ms: u64,
    window: u64,
}

impl Allowance {
    /// The allowance of the interval that contains `time`, in milliseconds.
    pub fn at(budget: &RuleBudget, time: i64) -> Self {
        let interval_ms = budget.interval_seconds.saturating_mul(1000);
        Self {
            events: budget.effects,
            interval_ms,
            window: time as u64 / interval_ms,
        }
    }

    /// Whether an event sent at `time` used the allowance of this interval.
    pub fn covers(&self, time: i64) -> bool {
        time as u64 / self.interval_ms == self.window
    }

    /// Whether a class that sent `used` events in this interval may send another.
    pub fn permits(&self, used: usize) -> bool {
        used < self.events as usize
    }

    /// When the next interval starts, in milliseconds. A held event is due then.
    pub fn renews_at(&self) -> u64 {
        (self.window + 1).saturating_mul(self.interval_ms)
    }

    /// How many events `rule` sent in this interval, for each label that a
    /// trigger had. Each label has an allowance of its own (VIEW-69).
    pub fn usage(
        &self,
        rule: RuleId,
        world: &World,
        labels: &LabelDictionary,
    ) -> Result<HashMap<FactoredLabel, usize>, KernelFault> {
        let mut usage = HashMap::new();
        for (key, row) in &world.rows {
            if key.relation.0 == rule.0
                && let Some(Value::Int(at)) = row.fields.get(&FieldId(6)).map(|v| &*v.value)
                && self.covers(*at)
            {
                let label = labels.resolve(&row.existence)?.clone();
                *usage.entry(label).or_default() += 1;
            }
        }
        Ok(usage)
    }
}

/// What the call's value reads once the event is recorded.
pub enum Outcome {
    /// An agent run that has no answer yet.
    Pending,
    /// Why the event was refused, and the label class of that error.
    Failed(ReasonClass, u32),
    /// The instance's creator, as whom the event would run, may no longer
    /// write to the space (VIEW-67). Holds the label class of that error.
    Stopped(u32),
    /// The handler's result, if it has one, and the label class of the call's
    /// value.
    Returned(Option<Stored>, u32),
}

/// Whether a rule's events run as the person whose act caused them (VIEW-90).
/// The events in the user scope do, and so does the run of an agent, which works
/// for the person who asked for it. Others run as the creator of the instance.
// SPEC-PENDING https://github.com/commonfabric/specs/pull/165
pub fn personal(rule: &RulePrincipal) -> bool {
    matches!(
        rule,
        RulePrincipal::Writer { scope, agent, .. } if *scope == Scope::PerUser || *agent
    )
}

/// The error of a call whose event would run as a creator without access.
pub const CREATOR_LOST_ACCESS: &str = "creator-lost-access";

/// The error of a call that is past [`HOP_LIMIT`]. A pattern shows it to the
/// person, who can start new calls.
pub const CHAIN_ENDED: &str = "Not started, because 32 calls already followed from one another \
without an act of a person. The count starts again when a person acts.";

/// The row that records an event sent under its key. While it exists, the
/// call sends nothing more under that key.
pub struct Marker {
    pub id: [u8; 32],
    pub instance: [u8; 32],
    pub owner: [u8; 32],
    pub partition: u32,
    /// The label class of the trigger.
    pub class: u32,
    pub depth: u32,
    pub actor: [u8; 32],
    pub time: i64,
    /// The outbox request that the handler made, if any.
    pub request: Option<[u8; 32]>,
    pub outcome: Outcome,
}

impl Marker {
    pub fn row(
        self,
        plan: &ExecutablePlan,
        rule: RuleId,
        indexes: impl IntoIterator<Item = Index>,
    ) -> Row {
        let class = self.class;
        let pending = matches!(self.outcome, Outcome::Pending);
        let mut output = BTreeMap::from([(1, Stored::Bool(pending))]);
        let mut result_class = class;
        let failed = |output: &mut BTreeMap<_, _>, message: &str, class| {
            if let RulePrincipal::Writer {
                agent: true,
                output: ty,
                ..
            } = plan.rules[&rule].principal
            {
                failure(plan, ty, output, class, message);
            } else {
                output.insert(0, Stored::text(&message.into()));
            }
        };
        match self.outcome {
            Outcome::Pending => {}
            Outcome::Failed(reason, label) => {
                let class = match reason {
                    ReasonClass::Budget => AgentFailure::Limit,
                    ReasonClass::Policy
                    | ReasonClass::Role(_)
                    | ReasonClass::Guard
                    | ReasonClass::Evidence => AgentFailure::Refused,
                    _ => AgentFailure::Other,
                };
                let ended = reason == ReasonClass::Budget && self.depth > HOP_LIMIT;
                let message = if ended { CHAIN_ENDED } else { reason.name() };
                failed(&mut output, message, class);
                result_class = label;
            }
            Outcome::Stopped(label) => {
                failed(&mut output, CREATOR_LOST_ACCESS, AgentFailure::Refused);
                result_class = label;
            }
            Outcome::Returned(value, label) => {
                output.extend(value.map(|value| (2, value)));
                result_class = label;
            }
        }
        let fields = BTreeMap::from([
            (0, Stored::Bytes(self.instance.to_vec())),
            (1, Stored::Bytes(self.id.to_vec())),
            (2, Stored::Bytes(self.id.to_vec())),
            (3, Stored::Int(i64::from(class))),
            (4, Stored::Int(i64::from(self.depth))),
            (
                5,
                Stored::Bytes(self.request.map_or_else(Vec::new, |id| id.to_vec())),
            ),
            (6, Stored::Int(self.time)),
            (7, Stored::Bytes(self.actor.to_vec())),
            (8, Stored::Int(i64::from(!pending))),
            (11, Stored::Record(output)),
        ]);
        Row {
            id: self.id,
            owner: self.owner,
            partition: self.partition,
            issuer: None,
            expiry: None,
            version: 0,
            occurrence: None,
            labels: RowLabels {
                declared: class,
                derived: class,
                integrity: class,
                existence: class,
                link: class,
            },
            field_labels: fields
                .keys()
                .map(|&field| (field, if field == 11 { result_class } else { class }))
                .collect(),
            fields,
            reference_labels: Default::default(),
            visibility: indexes.into_iter().map(|index| (index, class)).collect(),
        }
    }
}

/// Whether a value of the type can be a boolean.
fn includes_bool(plan: &ExecutablePlan, ty: TypeId) -> bool {
    match &plan.types[ty.0 as usize] {
        TypeDef::Bool => true,
        TypeDef::Optional { value } => includes_bool(plan, *value),
        TypeDef::Union { cases } => cases.values().any(|&case| includes_bool(plan, case)),
        _ => false,
    }
}

/// The value and label that a `once` call reads after its handler ran. The value
/// is absent if the handler returned none. An agent run has neither until its
/// response arrives.
pub fn returned(
    plan: &ExecutablePlan,
    rule: RuleId,
    run: &Run,
    labels: &mut LabelDictionary,
) -> Result<Option<(Option<Stored>, TimedLabel)>, Refusal> {
    let definition = &plan.rules[&rule];
    let RulePrincipal::Writer {
        agent: false,
        output,
        ..
    } = definition.principal
    else {
        return Ok(None);
    };
    let ty = member(plan, output, 2)?;
    let value = run.result.as_ref().map_err(|_| Refusal::InvalidInput)?;
    let handler = &plan.handlers[&definition.handler];
    // The result of a call that names no type is a boolean. It reads `true` when
    // the handler returned something else. A handler that never returns a boolean
    // gives a `true` that says nothing about its value.
    let untyped = match plan.types[ty.0 as usize] {
        TypeDef::Optional { value } => matches!(plan.types[value.0 as usize], TypeDef::Bool),
        ref ty => matches!(ty, TypeDef::Bool),
    };
    let (result, label) = if untyped && !includes_bool(plan, handler.result) {
        (Some(Stored::Bool(true)), labels.public())
    } else {
        let label = native::disclosure(value, labels).ok_or(Refusal::Refused)?;
        let unit = matches!(plan.types[ty.0 as usize], TypeDef::Unit);
        let mut content = value;
        while let Value::Some(inner) | Value::Union { payload: inner, .. } = &*content.value {
            content = inner;
        }
        let stored = match &*content.value {
            Value::Undefined if !unit => None,
            Value::Bool(returned) if untyped => Some(Stored::Bool(*returned)),
            _ if untyped => Some(Stored::Bool(true)),
            _ => Some(crate::client::encode_result(plan, ty, value)?),
        };
        (stored, label)
    };
    let label = labels
        .join_ids(&label, &run.branch_label)
        .map_err(|_| Refusal::Refused)?;
    Ok(Some((result, label)))
}

/// The message and class share the label of the whole output record.
fn failure(
    plan: &ExecutablePlan,
    output: TypeId,
    value: &mut BTreeMap<u32, Stored>,
    class: AgentFailure,
    message: &str,
) {
    value.insert(0, Stored::text(&message.into()));
    if member(plan, output, 4).is_ok() {
        value.insert(4, Stored::Enum(class as u32));
    }
}

/// Completes a run against the result schema the request stated.
pub fn answer(
    plan: &ExecutablePlan,
    output: TypeId,
    schema: &serde_json::Value,
    response: &OutboxResponse,
    row: &mut Row,
) -> Result<(), Refusal> {
    let ty = member(plan, output, 3)?;
    let Some(Stored::Record(value)) = row.fields.get_mut(&11) else {
        return Err(Refusal::InvalidInput);
    };
    let label = LabelDictionary::new().public();
    let answer = match response {
        OutboxResponse::Ok(bytes) => Text::from_index_key(bytes)
            .ok()
            .and_then(|text| String::from_utf16(&text.to_utf16()).ok()),
        _ => None,
    };
    let json = answer
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    let decoded = json.as_ref().and_then(|json| {
        let result = native::decode(schema, json, &label)?;
        crate::client::encode_field(plan, ty, &Datum::new(result, label.clone())).ok()
    });
    value.insert(1, Stored::Bool(false));
    if let Some(result) = decoded {
        value.insert(3, result);
    } else {
        let (class, reason) = match response {
            OutboxResponse::Error(Failure::Expired) => (
                AgentFailure::Other,
                "No agent answered this request within a day.",
            ),
            OutboxResponse::Error(Failure::Canceled) => {
                (AgentFailure::Canceled, "The agent request was canceled.")
            }
            OutboxResponse::Error(Failure::Denied) => {
                (AgentFailure::Refused, "The agent request was refused.")
            }
            OutboxResponse::Error(Failure::Timeout | Failure::Closed | Failure::Connector) => {
                (AgentFailure::Gateway, "Agent request failed")
            }
            OutboxResponse::Ok(bytes) => crate::space_instance::requests::failure(bytes)
                .or_else(|| {
                    answer
                        .as_deref()
                        .filter(|text| json.is_none() && !text.trim().is_empty())
                        .map(|text| (AgentFailure::Other, text))
                })
                .unwrap_or((AgentFailure::Other, "Agent request failed")),
            _ => (AgentFailure::Other, "Agent request failed"),
        };
        failure(plan, output, value, class, reason);
    }
    row.fields.insert(8, Stored::Int(1));
    Ok(())
}

fn member(plan: &ExecutablePlan, output: TypeId, field: u32) -> Result<TypeId, Refusal> {
    match &plan.types[output.0 as usize] {
        TypeDef::Record { fields } => fields.get(&field).map(|f| f.ty),
        _ => None,
    }
    .ok_or(Refusal::InvalidInput)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_firings_leave_the_public_allowance_available() {
        use crate::{Row, RowKey};
        use commonfabric_core_ir::identity::Id;

        let mut labels = LabelDictionary::new();
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("ada".into())]],
                ..Default::default()
            })
            .unwrap();
        let mut world = World::default();
        let budget = RuleBudget {
            fuel: 1000,
            effects: 2,
            interval_seconds: 1,
        };
        for (n, (relation, time, existence)) in [
            (1, 999, labels.public()),
            (1, 1000, private.clone()),
            (1, 1001, private.clone()),
            (1, 1002, labels.public()),
            (2, 1003, labels.public()),
        ]
        .into_iter()
        .enumerate()
        {
            let key = RowKey {
                relation: RelationId(relation),
                id: Id::from_bytes([n as u8; 32]),
            };
            let at = Datum::new(Value::Int(time), labels.public());
            world.rows.insert(
                key,
                Row {
                    existence,
                    fields: [(FieldId(6), at)].into(),
                },
            );
        }
        let allowance = Allowance::at(&budget, 1003);
        let usage = allowance.usage(RuleId(1), &world, &labels).unwrap();
        assert!(!allowance.permits(usage[labels.resolve(&private).unwrap()]));
        assert_eq!(usage[labels.resolve(&labels.public()).unwrap()], 1);
        assert!(allowance.permits(usage[labels.resolve(&labels.public()).unwrap()]));
        let renewed = Allowance::at(&budget, 2000);
        assert!(
            renewed
                .usage(RuleId(1), &world, &labels)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_refusal_stays_private_if_what_one_handler_used_is_not_known() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let run = |label: &TimedLabel| Run {
            branch_label: label.clone(),
            result: Ok(Datum::new(Value::Bool(true), public.clone())),
            changes: vec![],
            observations: Default::default(),
            fuel_used: 1,
            fuel_label: public.clone(),
            bound: None,
        };
        // The dictionary of the event does not have this label.
        let unknown = LabelDictionary::new()
            .intern(Label {
                confidentiality: vec![vec![Atom::User("ben".into())]],
                ..Default::default()
            })
            .unwrap();
        let own = vec![vec![Atom::User("ada".into())]];
        for (ran, expected) in [
            (vec![&public], vec![]),
            (vec![&public, &unknown], own.clone()),
            (vec![&unknown, &public], own),
        ] {
            let used = Used::default();
            for label in ran {
                used.begin();
                used.record(&run(label), &mut labels);
            }
            let refusal = used.refusal(&FactoredLabel::default(), "ada".into());
            assert_eq!(refusal.unwrap().confidentiality(), expected);
        }
    }

    #[test]
    fn an_allowance_renews_at_the_next_interval() {
        let budget = RuleBudget {
            fuel: 1,
            effects: 2,
            interval_seconds: 30,
        };
        let allowance = Allowance::at(&budget, 95_000);
        assert!(!allowance.covers(89_999));
        assert!(allowance.covers(90_000));
        assert!(allowance.covers(119_999));
        assert!(!allowance.covers(120_000));
        assert!(allowance.permits(1));
        assert!(!allowance.permits(2));
        assert_eq!(allowance.renews_at(), 120_000);
    }
}
