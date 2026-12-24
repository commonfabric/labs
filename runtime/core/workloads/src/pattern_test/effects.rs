//! Offline connector driver. Admission, budget, grant checks and response
//! commits run normally. Only the exchange with the remote endpoint is mocked.
use super::{execution::Snapshot, rules::row_order, *};
use commonfabric_core_exec::{
    demand::Consumer,
    eval::EventOrigin,
    outbox::{
        DerivedRequestKey, DerivedRequests, Failure, OutboxCheck, OutboxResponse, PayerConfig,
        SinkSpec,
        derived::{Binding, Demand, DerivedFailure, Site},
        native::{self, Request, Slot, input},
    },
    requests::{Asked, Classes, Host},
};
use commonfabric_core_kernel::{Atom, FactoredLabel, IntegrityAtom};
use commonfabric_core_server::connectors::AgentPayload;
use commonfabric_core_store::{
    events::{Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId},
    labels::{Grant, LabelStore},
    outbox::{Egress, Outbox},
    sequencer::QueuedEvent,
};
use std::{
    cell::RefCell,
    collections::{BTreeSet as Set, VecDeque, btree_map::Entry},
    num::NonZeroU64,
    ops::{Deref, DerefMut},
    rc::Rc,
};

type Id = [u8; 32];
pub(super) struct Writer(pub(super) Outbox);
impl Deref for Writer {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.0.store()
    }
}
impl DerefMut for Writer {
    fn deref_mut(&mut self) -> &mut Store {
        self.0.store_mut()
    }
}

pub(super) struct Effects {
    installer: PrincipalId,
    turns: Map<(usize, RuleId), (usize, u32, String)>,
    dialogs: Map<(usize, RuleId), dialog::Dialog<'static>>,
    pub(super) sinks: Map<Id, SinkSpec>,
    replies: Map<Id, VecDeque<Result<Reply>>>,
    requests: Map<(usize, RuleId), DerivedRequests>,
}

pub(super) fn did(id: &Id) -> String {
    commonfabric_core_identity::MlDsa65Did::from_digest(*id).to_string()
}
pub(super) fn grant(sink: Id, principal: PrincipalId) -> Id {
    content_hash(&[sink, principal.0].concat())
}
fn config() -> AdmissionConfig {
    AdmissionConfig {
        block_size: 1.try_into().unwrap(),
        ..Default::default()
    }
}

pub(super) fn open(
    mut store: Store,
    instances: &[Instance],
    installer: PrincipalId,
    members: &[PrincipalId],
) -> Result<(Writer, Effects)> {
    let mut sinks = Map::new();
    for instance in instances {
        for effect in instance.plan.verified().effects.values() {
            let name = text(&effect.sink);
            let sink_id = content_hash(name.as_bytes());
            sinks
                .entry(sink_id)
                .or_insert(SinkSpec {
                    sink_id,
                    ceiling: vec![],
                    response_confidentiality: vec![],
                    integrity: vec![IntegrityAtom::PolicyCertified {
                        policy_id: name,
                        enforcer: None,
                    }],
                    repeatable: effect.repeatable,
                    idempotent: true,
                    max_retries: 0,
                    max_response_bytes: 262144,
                })
                .repeatable |= effect.repeatable;
        }
    }
    if !sinks.is_empty() {
        LabelStore::open(&store)
            .map_err(debug)?
            .write(&mut store, |tx| {
                for &sink in sinks.keys() {
                    // Each member's `agent` call runs in their own harness.
                    let every = sink == content_hash(b"harness");
                    let others = members.iter().filter(|&&m| every && m != installer);
                    for &member in std::iter::once(&installer).chain(others) {
                        tx.record_grant(Grant {
                            id: grant(sink, member),
                            kind: "send".into(),
                            resource: sink,
                            grantee: Atom::User(did(&member.0)),
                            deadline: None,
                        })?;
                    }
                }
                Ok(())
            })
            .map_err(debug)?;
    }
    let outbox = Outbox::open(EventAdmission::open(store, config(), 0, |_| Ok(())).map_err(debug)?)
        .map_err(debug)?;
    Ok((
        Writer(outbox),
        Effects {
            installer,
            sinks,
            turns: Map::new(),
            dialogs: Map::new(),
            replies: Map::new(),
            requests: Map::new(),
        },
    ))
}

pub(super) fn event(
    store: &mut Writer,
    time: i64,
    principal: PrincipalId,
    hash: Id,
    target: EventTarget,
) -> Result<QueuedEvent> {
    let Admission::New(entry) = store
        .0
        .admission_mut()
        .admit(principal, target, None, time, time)
        .map_err(debug)?
    else {
        return Err("admission failed".into());
    };
    let seed = commonfabric_core_identity::derive_child_seed(
        &hash,
        &format!("effects/{}", entry.ingress()),
    );
    Ok(entry.queue(hash, vec![], None, time, seed))
}

pub(super) type Refused = Map<DerivedRequestKey, &'static str>;

struct Projected {
    /// The position among the requests of the projection.
    order: usize,
    /// The list rows that the request belongs to.
    owners: Vec<Option<commonfabric_core_ir::identity::Id>>,
    rule: RuleId,
    payload: Vec<u8>,
    label: FactoredLabel,
    absent: bool,
    /// The response is absent, pending or failed.
    unsettled: bool,
}

/// Collects the requests of one projection. The runner sends them afterward.
pub(super) struct Requests {
    sites: Map<RuleId, (Site, Id)>,
    /// The calls with `maxRequests: 0`, which read an error (EFFECT-29).
    closed: Set<RuleId>,
    classes: Classes,
    time: u64,
    refused: Refused,
    asked: RefCell<Map<DerivedRequestKey, Projected>>,
    /// The stored responses without an answer that the projection reads.
    pub(super) pending: RefCell<Set<Id>>,
}

impl Host for Requests {
    fn key(
        &self,
        rule: RuleId,
        request: &Request,
        labels: &LabelDictionary,
    ) -> std::result::Result<DerivedRequestKey, &'static str> {
        let (site, sink) = &self.sites[&rule];
        let label = labels.resolve(&request.label).map_err(|_| "Denied")?;
        let class = self.classes.name(label).ok_or("Denied")?;
        let key = request.key(site, *sink, class, self.time);
        let mut asked = self.asked.borrow_mut();
        let order = asked.len();
        asked.entry(key).or_insert_with(|| Projected {
            order,
            owners: vec![],
            rule,
            payload: request.bytes.clone(),
            label: label.clone(),
            absent: false,
            unsettled: false,
        });
        Ok(key)
    }

    fn absent(
        &self,
        asked: Asked,
        _: &World,
        _: &LabelDictionary,
    ) -> std::result::Result<(), &'static str> {
        if self.closed.contains(&asked.rule) {
            return Err("Budget");
        }
        if let Some(&error) = self.refused.get(&asked.key) {
            return Err(error);
        }
        let mut requests = self.asked.borrow_mut();
        if let Some(request) = requests.get_mut(&asked.key) {
            request.owners.push(asked.owner);
            request.absent = true;
            request.unsettled = true;
        }
        Ok(())
    }

    fn unsettled(&self, asked: Asked, pending: bool) {
        if let Some(request) = self.asked.borrow_mut().get_mut(&asked.key) {
            request.owners.push(asked.owner);
            request.unsettled = true;
        }
        if pending {
            let mut pending = self.pending.borrow_mut();
            pending.insert(*asked.response.as_bytes());
        }
    }
}

impl Effects {
    pub(super) fn mock(&mut self, name: &str, r: Result<Reply>) {
        self.replies
            .entry(content_hash(name.as_bytes()))
            .or_default()
            .push_back(r);
    }

    fn exchange(&mut self, sink: Id, payload: &[u8], dialog: bool) -> OutboxResponse {
        let Some(reply) = self.replies.get_mut(&sink).and_then(VecDeque::pop_front) else {
            return OutboxResponse::Error(Failure::Connector);
        };
        let Reply {
            body: s,
            status,
            headers,
        } = match reply {
            Ok(reply) => reply,
            Err(e) if e == "Unknown" => return OutboxResponse::Unknown,
            Err(e) => {
                return OutboxResponse::Error(match e.as_str() {
                    "Denied" => Failure::Denied,
                    "Timeout" => Failure::Timeout,
                    "Decode" => Failure::Decode,
                    "Closed" => Failure::Closed,
                    "Canceled" => Failure::Canceled,
                    "Expired" => Failure::Expired,
                    "Digest" => Failure::Digest,
                    "Destination" => Failure::Destination,
                    _ => Failure::Connector,
                });
            }
        };
        let bytes = if AgentPayload::decode(payload).is_some() {
            Text::from(s.as_str()).index_key().to_vec()
        } else if dialog && serde_json::from_str::<Json>(&s).is_ok_and(|v| v.get("calls").is_some())
        {
            s.into_bytes()
        } else if let Some(end) = payload.iter().position(|byte| *byte == b'\n') {
            let request: Json = serde_json::from_slice(&payload[..end]).unwrap_or_default();
            let asked = |name: &String| {
                request["responseHeaders"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|asked| asked == name))
            };
            let headers: Map<_, _> = headers.into_iter().filter(|(k, _)| asked(k)).collect();
            format!("{}\n{s}", json!({"headers": headers, "status": status})).into_bytes()
        } else if serde_json::from_slice::<Json>(payload).is_ok_and(|v| v.get("schema").is_some()) {
            s.into_bytes()
        } else {
            json!({"text":s}).to_string().into_bytes()
        };
        if bytes.len() > self.sinks[&sink].max_response_bytes {
            return OutboxResponse::Error(Failure::Decode);
        }
        OutboxResponse::Ok(bytes)
    }

    /// Sends the requests of one site that no response answers, and cancels
    /// the ones that nothing demands anymore.
    fn fire(
        &mut self,
        store: &mut Writer,
        time: i64,
        hash: Id,
        at: (usize, RuleId),
        site: &Site,
    ) -> Result<()> {
        let queued = event(store, time, self.installer, hash, site.target())?;
        let check = OutboxCheck {
            sinks: &self.sinks,
            subject: did,
        };
        if let Some(requests) = self.requests.get_mut(&at) {
            requests.fire(&mut store.0, &check, queued).map_err(debug)?;
        }
        Ok(())
    }
}

impl Runner<'_> {
    /// Binds the transcript of each dialog that `view` reads.
    pub(super) fn bind_dialogs(
        &mut self,
        index: usize,
        view: ViewId,
        snap: &mut execution::Snapshot,
    ) -> Result<()> {
        let instance = &self.instances[index];
        let plan = instance.plan.verified();
        for (&id, rule) in &plan.rules {
            let Some(input) = input(&plan, id) else {
                continue;
            };
            if !matches!(rule.trigger, RuleTrigger::Change)
                || !plan.views[&view]
                    .inputs
                    .contains(&ViewInput::Binding { input })
            {
                continue;
            }
            let history = match self.effects.dialogs.get(&(index, id)) {
                Some(dialog) => dialog.messages(&self.store).map_err(debug)?,
                None => vec![],
            };
            render(
                &self.store,
                &mut self.labels,
                &mut snap.world,
                Slot {
                    plan: &plan,
                    instance: instance.id,
                    input,
                    relation: RelationId(id.0),
                },
                &history,
            )?;
        }
        Ok(())
    }

    /// Returns a host for one projection, or `None` if the plan has no request.
    /// Each key in `refused` reads as its error.
    pub(super) fn requests(&self, index: usize, refused: Refused) -> Result<Option<Rc<Requests>>> {
        let instance = &self.instances[index];
        let plan = instance.plan.verified();
        let mut sites = Map::new();
        for &id in plan.rules.keys().filter(|&&id| plan.reply(id).is_some()) {
            let name = text(&plan.effects[&EffectId(id.0)].sink);
            let site = Site::from_plan(&plan, instance.id, id, &name).map_err(debug)?;
            sites.insert(id, (site, content_hash(name.as_bytes())));
        }
        if sites.is_empty() {
            return Ok(None);
        }
        let classes = LabelStore::open(&self.store).map_err(debug)?;
        let mut closed = Set::from_iter(sites.keys().copied());
        closed.retain(|id| plan.rules[id].budget.effects == 0);
        Ok(Some(Rc::new(Requests {
            sites,
            closed,
            classes: Classes::new(&classes),
            time: self.time as u64,
            refused,
            asked: Default::default(),
            pending: Default::default(),
        })))
    }

    /// The requests of one projection without a settled response, in the order in
    /// which replies are given, each under the class that the store has for it.
    fn asked(
        &mut self,
        snap: &Snapshot,
        projected: &Requests,
    ) -> Result<Vec<(DerivedRequestKey, Projected)>> {
        let asked = projected.asked.take().into_iter();
        let mut asked = Vec::from_iter(asked.filter(|(_, request)| request.unsettled));
        let order = row_order(&snap.world);
        let place = |row: &Option<_>| row.map(|row| order.get(&row).copied());
        // Rows with equal prompts share a request, which has the first one's place.
        // Requests outside a list have the order of their rules.
        asked.sort_by_cached_key(|(_, request)| {
            let first = request.owners.iter().map(place).min();
            let rule = first.flatten().is_none().then_some(request.rule);
            (first, rule, request.order)
        });
        for (key, request) in &mut asked {
            let mut classes = LabelStore::open(&self.store).map_err(debug)?;
            key.label_class = match classes.find_class(&request.label) {
                Some(class) => class,
                None => classes
                    .write(&mut self.store, |tx| tx.intern_class_shape(&request.label))
                    .map_err(debug)?,
            };
        }
        Ok(asked)
    }

    /// The stored responses that one projection waits for.
    pub(super) fn awaited(&mut self, snap: &Snapshot, projected: &Requests) -> Result<Set<Id>> {
        let asked = self.asked(snap, projected)?.into_iter();
        let absent = asked.filter(|(_, request)| request.absent);
        let absent = absent.map(|(key, _)| key.row_id(&snap.identity));
        Ok(absent.chain(projected.pending.take()).collect())
    }

    /// Sends the requests that one projection for `consumer` computed. Returns
    /// the ones that the dispatcher refused. A rule waits for the answers on
    /// behalf of the session in `cause`.
    pub(super) fn send_requests(
        &mut self,
        actor: usize,
        index: usize,
        (consumer, cause): (Consumer, Option<usize>),
        snap: &Snapshot,
        projected: &Requests,
    ) -> Result<Refused> {
        let viewer = self.actors[self.session_principals[actor]]
            .session
            .principal;
        let installer = self.effects.installer;
        let now = self.time as u64;
        let mut asked = self.asked(snap, projected)?;
        let plan = self.instances[index].plan.verified();
        let runs_agent = matches!(consumer, Consumer::Rule(id) if rules::agent_rule(&plan, id));
        // A time's chain leaves the earlier requests of an `agent` call to a
        // person's change.
        if let Some(before) = self.rules.before.as_ref()
            && runs_agent
        {
            asked.retain(|(key, request)| {
                !request.absent || !before.contains(&key.row_id(&snap.identity))
            });
        }
        let demand = |key: &DerivedRequestKey| Demand {
            consumer,
            row: key.row_id(&snap.identity),
        };
        for (&id, (site, sink_id)) in &projected.sites {
            let sent = Vec::from_iter(asked.iter().filter(|(_, r)| r.rule == id));
            let requests = self.effects.requests.entry((index, id));
            if sent.is_empty() && matches!(requests, Entry::Vacant(_)) {
                continue;
            }
            let requests = requests.or_insert_with(|| {
                DerivedRequests::new(
                    site.clone(),
                    Binding {
                        sink_id: *sink_id,
                        parameters: vec![],
                        allow_demand: true,
                        payer: Some(PayerConfig::Installer(installer)),
                        grant: grant(*sink_id, installer),
                        expires_at_ms: i64::MAX,
                        debounce_ms: 0,
                        max_requests: plan.rules[&id].budget.effects,
                        charge_per_request: 0,
                        charge_limit: 0,
                        interval_ms: NonZeroU64::MIN,
                    },
                )
            });
            let rows = sent.iter().map(|(key, _)| demand(key).row).collect();
            let released = requests.retain(consumer, &rows);
            for (key, request) in sent {
                if request.absent {
                    // An earlier projection can have left it over the rate.
                    requests.release(demand(key));
                } else {
                    let (class, payload) = (key.label_class, request.payload.clone());
                    requests.demand(demand(key), viewer, class, payload, now);
                }
            }
            if released {
                self.effects
                    .fire(&mut self.store, self.time, plan.hash().0, (index, id), site)?;
            }
        }
        // The outbox orders the requests of one batch by their keys, so each
        // is a batch of its own.
        let mut refused = Map::new();
        let mut full = Set::new();
        for (key, request) in asked.iter().filter(|(_, request)| request.absent) {
            let (id, class) = (request.rule, key.label_class);
            if full.contains(&(id, class)) {
                refused.insert(*key, "Budget");
                continue;
            }
            let site = &projected.sites[&id].0;
            let requests = self.effects.requests.get_mut(&(index, id));
            let requests = requests.ok_or("missing request site")?;
            requests.demand(demand(key), viewer, class, request.payload.clone(), now);
            self.effects
                .fire(&mut self.store, self.time, plan.hash().0, (index, id), site)?;
            let requests = self.effects.requests.get_mut(&(index, id));
            let requests = requests.ok_or("missing request site")?;
            let error = match requests.refusal(key) {
                None => continue,
                Some(DerivedFailure::MissingPayer) => "MissingPayer",
                Some(DerivedFailure::Budget) => {
                    requests.release(demand(key));
                    full.insert((id, class));
                    "Budget"
                }
                Some(DerivedFailure::Unknown) => "Unknown",
                Some(DerivedFailure::Sink(_)) => "Denied",
            };
            refused.insert(*key, error);
        }
        if let Some(cause) = cause {
            let asked = asked.iter().filter(|(_, request)| request.absent);
            for (key, _) in asked.filter(|(key, _)| !refused.contains_key(key)) {
                self.rules.wait(key.row_id(&snap.identity), cause);
            }
        }
        Ok(refused)
    }

    pub(super) fn settle(&mut self) -> Result<()> {
        loop {
            let ready = self.store.0.ready().map_err(debug)?;
            let mut answered = false;
            let mut waits = false;
            for id in ready {
                let out = &mut self.store.0;
                let req = out.request(id).map_err(debug)?.ok_or("missing request")?;
                // A run waits until a harness takes it (EFFECT-62).
                if AgentPayload::decode(&req.payload_bytes).is_some()
                    && self
                        .effects
                        .replies
                        .get(&req.sink_id)
                        .is_none_or(VecDeque::is_empty)
                {
                    waits = true;
                    continue;
                }
                answered = true;
                let check = OutboxCheck {
                    sinks: &self.effects.sinks,
                    subject: did,
                };
                let permission = check.verify(out.store(), &req, self.time).map(|_| ());
                if permission.is_ok() {
                    out.reserve(&req, self.time).map_err(debug)?;
                }
                let req = out
                    .request(id)
                    .map_err(debug)?
                    .ok_or("missing reservation")?;
                let dialog = self.effects.dialogs.values().any(|d| {
                    d.instance == req.binding.instance && d.model.receiver == req.binding.handler
                });
                let response = match permission {
                    Ok(()) => self
                        .effects
                        .exchange(req.sink_id, &req.payload_bytes, dialog),
                    Err(f) => OutboxResponse::Error(f),
                };
                if permission.is_ok() && response != OutboxResponse::Unknown {
                    out.record(
                        &req,
                        Egress {
                            response: response.clone(),
                            recorded_at_ms: self.time,
                            retry: false,
                        },
                    )
                    .map_err(debug)?;
                }
                let req = out.request(id).map_err(debug)?.ok_or("missing egress")?;
                out.settle(&req, response).map_err(debug)?;
                let index = self
                    .instances
                    .iter()
                    .position(|i| i.id == req.binding.instance)
                    .ok_or("missing instance")?;
                let began = self.began(&req)?;
                // An answer to a time's chain starts only the runs that it
                // makes due itself.
                let before = match began.by_time {
                    true => Some(self.due_runs(began.session, index)?),
                    false => None,
                };
                let out = &mut self.store.0;
                let plan = self.instances[index].plan.verified();
                let (&effect, _) = plan
                    .effects
                    .iter()
                    .find(|(_, e)| e.receiver.0 == req.binding.handler)
                    .ok_or("missing receiver")?;
                let target = EventTarget {
                    instance: req.binding.instance,
                    handler: req.binding.handler,
                    owning_row: req.binding.owning_row,
                };
                let ingress = out
                    .response(id)
                    .map_err(debug)?
                    .ok_or("missing response")?
                    .ingress;
                let queued = QueuedEvent {
                    ingress,
                    principal: req.principal.0,
                    plan_hash: plan.hash().0,
                    target: target.encode(),
                    retry_key: None,
                    arguments: vec![],
                    evidence: None,
                    admitted_at_ms: self.time,
                    random_seed: id,
                };
                if req.binding.owning_row.is_some()
                    && rules::records_firing(&plan, RelationId(effect.0))
                {
                    rules::receive(&plan, RuleId(effect.0), &req, out, queued)?;
                } else if let Some(requests) = self.effects.requests.get(&(index, RuleId(effect.0)))
                {
                    requests.receive(out, queued).map_err(debug)?;
                } else if let Some(d) = self.effects.dialogs.get(&(index, RuleId(effect.0))) {
                    d.run(
                        out,
                        &OutboxCheck {
                            sinks: &self.effects.sinks,
                            subject: did,
                        },
                        queued,
                        dialog::Action::Receive,
                    )
                    .map_err(debug)?;
                    self.advance_dialog((index, RuleId(effect.0)))?;
                }
                self.run_chain((began.session, index, None), before, None)?;
            }
            self.rules.waits(waits);
            if !answered {
                break;
            }
        }
        Ok(())
    }
}

use commonfabric_core_exec::outbox::dialog::{self, RoleKind, Status};

fn render(
    store: &Store,
    labels: &mut LabelDictionary,
    world: &mut World,
    slot: Slot<'_>,
    history: &[dialog::Message],
) -> Result<()> {
    let classes = LabelStore::open(store).map_err(debug)?;
    let mut label = labels.public();
    let mut rows = vec![];
    let mut pending = false;
    for m in history {
        let source = labels
            .intern(
                classes
                    .class_shape(m.label)
                    .ok_or("missing message class")?
                    .clone(),
            )
            .map_err(debug)?;
        label = labels.join_ids(&label, &source).map_err(debug)?;
        pending |= m.status == Status::Pending;
        let role = match m.role {
            RoleKind::Person => "user",
            RoleKind::Model => "assistant",
            RoleKind::ToolCall => "call",
            RoleKind::ToolResult => "tool",
        };
        let state = match m.status {
            Status::Pending => "pending",
            Status::Stopped => "stopped",
            Status::Error => "error",
            Status::Settled => "settled",
        };
        let fields = [role, state, m.text.as_str()]
            .into_iter()
            .enumerate()
            .map(|(i, s)| (i as u32, Datum::new(Value::Text(s.into()), label.clone())))
            .collect();
        rows.push(Datum::new(Value::Record(fields), label.clone()));
    }
    let datum = |v| Datum::new(v, label.clone());
    slot.bind(
        world,
        FieldId(12),
        datum(Value::Record(
            [
                (0, datum(Value::Array(rows))),
                (1, datum(Value::Bool(pending))),
            ]
            .into(),
        )),
    );
    Ok(())
}

impl Runner<'_> {
    pub(super) fn dialog_command(
        &mut self,
        actor: usize,
        index: usize,
        handler: HandlerId,
        arg: &Datum,
        snap: &mut execution::Snapshot,
    ) -> Result<Option<Disposition>> {
        let instance = &self.instances[index];
        let plan = instance.plan.verified();
        let principal = self.actors[self.session_principals[actor]]
            .session
            .principal;
        for (&id, rule) in &plan.rules {
            if !matches!(rule.trigger, RuleTrigger::Change) || input(&plan, id).is_none() {
                continue;
            }
            let result = Evaluator::new(
                &plan,
                &snap.world,
                &snap.session,
                &snap.identity,
                &Default::default(),
                &Default::default(),
            )
            .query(
                rule.query,
                &[],
                &mut self.labels,
                FUEL,
                &mut Default::default(),
            )
            .map_err(debug)?;
            let [row] = result.rows.as_slice() else {
                return Err("expected a dialog configuration".into());
            };
            let payload = row.field(FieldId(0)).map_err(debug)?;
            let Value::Record(fields) = &*payload.value else {
                return Err("missing dialog options".into());
            };
            if !(0..=10).all(|i| fields.contains_key(&i)) {
                return Err("incomplete dialog options".into());
            }
            let int = |i| match *fields[&i].value {
                Value::Int(n) => u32::try_from(n).map_err(debug),
                _ => Err("invalid dialog budget".into()),
            };
            let (add, stop, clear) = (int(6)?, int(7)?, int(8)?);
            if handler.0 != add && handler.0 != stop && handler.0 != clear {
                continue;
            }
            let target = EventTarget {
                instance: instance.id,
                handler: handler.0,
                owning_row: None,
            };
            let queued = event(&mut self.store, self.time, principal, plan.hash().0, target)?;
            let mut destinations = plan.handlers[&handler].effects.sends.iter();
            let Some(commonfabric_core_ir::plan::EventTarget::Handler { handler: command }) =
                destinations.next()
            else {
                return Err("missing dialog command".into());
            };
            snap.world.destinations.insert(
                commonfabric_core_exec::runtime::Destination::Handler(*command),
                commonfabric_core_exec::runtime::WritePolicy {
                    ceiling: self.labels.public(),
                    integrity: None,
                },
            );
            let bindings = Default::default();
            let authority = Default::default();
            let mut evaluator = Evaluator::new(
                &plan,
                &snap.world,
                &snap.session,
                &snap.identity,
                &bindings,
                &authority,
            );
            evaluator.origin = EventOrigin::Session;
            let run = evaluator.invoke(
                handler,
                vec![arg.clone()],
                queued.ingress,
                &mut self.labels,
                FUEL,
                &snap.display,
            );
            let (run, _) = match run {
                Ok(run) => run,
                Err(d) => return Ok(Some(d)),
            };
            let [send] = run.changes.as_slice() else {
                return Err("expected one dialog command".into());
            };
            let Change::Send(sent, arg) = &send.change else {
                return Err("expected dialog command".into());
            };
            if sent != command {
                return Err("incorrect dialog command".into());
            }
            let mut message_label = self
                .labels
                .join_ids(&arg.label, &send.label)
                .map_err(debug)?;
            if let Value::Record(fields) = &*arg.value {
                for value in fields.values() {
                    message_label = self
                        .labels
                        .join_ids(&message_label, &value.label)
                        .map_err(debug)?;
                }
            }
            let Value::Text(system) = &*fields[&0].value else {
                return Err("invalid system prompt".into());
            };
            let mut label = self
                .labels
                .join_ids(&result.existence, &row.record.label)
                .map_err(debug)?;
            for v in fields.values().chain([payload]) {
                label = self.labels.join_ids(&label, &v.label).map_err(debug)?;
            }
            let mut classes = LabelStore::open(&self.store).map_err(debug)?;
            let mut class = |label: &TimedLabel| -> Result<u32> {
                let shape = self.labels.resolve(label).map_err(debug)?;
                if let Some(id) = classes.find_class(shape) {
                    return Ok(id);
                }
                classes
                    .write(&mut self.store, |tx| tx.intern_class_shape(shape))
                    .map_err(debug)
            };
            let prompt = class(&label)?;
            let action = if handler.0 == add {
                let Value::Record(data) = &*arg.value else {
                    return Err("missing message".into());
                };
                let Value::Text(s) = &*data[&0].value else {
                    return Err("invalid message".into());
                };
                dialog::Command::Action(dialog::Action::AddMessage(text(s), class(&message_label)?))
            } else if handler.0 == clear {
                dialog::Command::Clear(clear)
            } else {
                dialog::Command::Action(dialog::Action::Stop)
            };
            let effect = &plan.effects[&EffectId(id.0)];
            let sink = content_hash(text(&effect.sink).as_bytes());
            let Operator::ApplyWithArguments { site, .. } =
                plan.queries[&rule.query].nodes[0].operator
            else {
                return Err("missing turn rule".into());
            };
            let Value::Text(description) = &*fields[&9].value else {
                return Err("invalid tools".into());
            };
            let descriptions: Map<String, Json> =
                serde_json::from_str(&text(description)).map_err(debug)?;
            let mut tools = Map::new();
            for (name, tool) in descriptions {
                let number = |key: &str| {
                    u32::try_from(tool[key].as_u64().ok_or("missing tool binding")?).map_err(debug)
                };
                let (handler, view) = match tool["kind"].as_str() {
                    Some("verb") => {
                        let handler = number("handler")?;
                        if !plan
                            .interface
                            .verbs
                            .values()
                            .any(|v| v.handler.0 == handler)
                        {
                            return Err("unexported tool".into());
                        }
                        (handler, None)
                    }
                    Some("view") => {
                        let view = number("view")?;
                        if !plan.interface.outputs.contains_key(&ViewId(view)) {
                            return Err("unexported view".into());
                        }
                        (rule.handler.0, Some(view))
                    }
                    _ => return Err("unknown tool".into()),
                };
                tools.insert(
                    name,
                    dialog::Tool {
                        handler,
                        confirmation: false,
                        operation: dialog::Operation::Export {
                            view,
                            input: tool["input"].clone(),
                            result: tool["result"].clone(),
                        },
                    },
                );
            }
            let Value::Text(model) = &*fields[&10].value else {
                return Err("invalid model".into());
            };
            let model = text(model);
            let d = dialog::Dialog {
                instance: instance.id,
                plan: plan.hash().0,
                principal,
                relation: commonfabric_core_store::schema::RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(id.0),
                },
                facts: &[],
                ceiling: vec![],
                system: text(system),
                model: dialog::Destination {
                    sink,
                    grant: grant(sink, principal),
                    site,
                    receiver: effect.receiver.0,
                    expires_at_ms: i64::MAX,
                },
                budget: dialog::Budget {
                    turns: int(1)? as usize,
                    steps_per_turn: int(2)? as usize,
                    hops: int(3)? as usize,
                    charge_per_request: int(4)?,
                    charge_limit: int(5)?.into(),
                },
                add,
                stop,
                rule: rule.handler.0,
                approve: u32::MAX,
                verify_gesture: |_, _| None,
                tools,
            };
            let target = |handler| EventTarget {
                instance: instance.id,
                handler,
                owning_row: None,
            };
            let check = OutboxCheck {
                sinks: &self.effects.sinks,
                subject: did,
            };
            let Some(report) = d
                .run_compiled(
                    &mut self.store.0,
                    &check,
                    queued,
                    action,
                    &mut |_, _, _, _, _| Ok(None),
                )
                .map_err(debug)?
                .filter(|r| r.accepted == 1)
            else {
                return Ok(Some(execution::refused(ReasonClass::Handler)));
            };
            if handler.0 == add {
                let queued = event(
                    &mut self.store,
                    self.time,
                    principal,
                    d.plan,
                    target(d.rule),
                )?;
                d.run_compiled(
                    &mut self.store.0,
                    &check,
                    queued,
                    dialog::Command::Generate(&model, prompt),
                    &mut |_, _, _, _, _| Ok(None),
                )
                .map_err(debug)?;
            }
            self.effects
                .turns
                .insert((index, id), (actor, prompt, model));
            self.effects.dialogs.insert((index, id), d);
            use commonfabric_core_store::schema::{
                Value as Stored,
                outcome::{Positions, Shown},
            };
            return Ok(Some(Disposition::Committed {
                positions: Positions {
                    space: report.durable.space_position,
                    user: None,
                },
                result: Shown::Value(Stored::Unit),
                minted: vec![],
            }));
        }
        Ok(None)
    }
}

impl Runner<'_> {
    // Dispatch calls in response order. Each call and its result share the
    // verb's sequencer commit. Only a successful final result starts a step.
    fn advance_dialog(&mut self, key: (usize, RuleId)) -> Result<()> {
        let (actor, prompt, model) = self.effects.turns[&key].clone();
        let d = self.effects.dialogs.remove(&key).ok_or("missing dialog")?;
        let mut follow = false;
        loop {
            let rows = d.messages(&self.store).map_err(debug)?;
            let Some(m) = rows
                .iter()
                .find(|m| m.status == Status::Pending && m.role == RoleKind::ToolCall)
            else {
                break;
            };
            let call = m.call.as_ref().ok_or("missing call")?;
            let tool = &d.tools[&call.name];
            let target = EventTarget {
                instance: d.instance,
                handler: tool.handler,
                owning_row: Some(m.id),
            };
            let queued = event(&mut self.store, self.time, d.principal, d.plan, target)?;
            let mut snap = self.snapshot(actor, key.0)?;
            let plan = self.instances[key.0].plan.verified();
            let check = OutboxCheck {
                sinks: &self.effects.sinks,
                subject: did,
            };
            let report = d
                .run_compiled(
                    &mut self.store.0,
                    &check,
                    queued,
                    dialog::Command::Action(dialog::Action::Dispatch(m.id)),
                    &mut |store, event, tool, input, label| {
                        let bindings = Default::default();
                        let authority = Default::default();
                        let eval = Evaluator::new(
                            &plan,
                            &snap.world,
                            &snap.session,
                            &snap.identity,
                            &bindings,
                            &authority,
                        );
                        let id = HandlerId(tool.handler);
                        let label = self
                            .labels
                            .intern(label.clone())
                            .map_err(|_| binding::Error::Format("invalid tool label"))?;
                        let dialog::Operation::Export {
                            view,
                            input: schema,
                            result,
                        } = &tool.operation
                        else {
                            return Ok(None);
                        };
                        let Some(value) = serde_json::from_str(input)
                            .ok()
                            .and_then(|data| native::decode(schema, &data, &label))
                        else {
                            return Ok(None);
                        };
                        let arg = Datum::new(value, label);
                        if let Some(view) = view {
                            let view = ViewId(*view);
                            let query = &plan.queries[&plan.views[&view].query];
                            let args = if query
                                .parameters
                                .iter()
                                .any(|p| matches!(p.source, ParameterSource::Caller))
                            {
                                vec![arg]
                            } else {
                                vec![]
                            };
                            let Some((rows, label)) = native::read_tool(
                                &eval,
                                view,
                                &args,
                                &mut self.labels,
                                &snap.display,
                                FUEL,
                            ) else {
                                return Ok(None);
                            };
                            let data = if matches!(query.identity, ElementIdentity::Input { .. }) {
                                Datum::new(Value::Array(rows), self.labels.public())
                            } else if let [row] = rows.as_slice() {
                                row.clone()
                            } else {
                                return Ok(None);
                            };
                            let Some(data) = native::encode_data(result, &data) else {
                                return Ok(None);
                            };
                            return Ok(Some(dialog::ToolResult {
                                writes: vec![],
                                text: data.to_string(),
                                label,
                            }));
                        }
                        let mut args = vec![arg];
                        for &input in plan.handlers[&id].state.values() {
                            let Ok(arg) = eval.input(input, &mut self.labels) else {
                                return Ok(None);
                            };
                            args.push(arg);
                        }
                        let Ok((
                            run,
                            Disposition::Committed {
                                result: commonfabric_core_store::schema::outcome::Shown::Value(_),
                                ..
                            },
                        )) = eval.invoke(
                            id,
                            args,
                            event.ingress,
                            &mut self.labels,
                            FUEL,
                            &snap.display,
                        )
                        else {
                            return Ok(None);
                        };
                        let Ok(returned) = &run.result else {
                            return Ok(None);
                        };
                        let Some(disclosure) = native::disclosure(returned, &mut self.labels)
                        else {
                            return Ok(None);
                        };
                        let Ok(observed) = self.labels.join_ids(&run.branch_label, &disclosure)
                        else {
                            return Ok(None);
                        };
                        let Ok(shape) = self.labels.resolve(&observed) else {
                            return Ok(None);
                        };
                        if !shape.confidentiality().is_empty() || !shape.exchange_units().is_empty()
                        {
                            return Ok(None);
                        }
                        let output = commonfabric_core_kernel::Label {
                            integrity: shape.integrity().to_vec(),
                            confidentiality: vec![],
                        };
                        let missing = matches!(*returned.value, Value::Undefined);
                        let text = if missing || result == "unit" {
                            "Committed".into()
                        } else {
                            let Some(data) = native::encode_data(result, returned) else {
                                return Ok(None);
                            };
                            data.to_string()
                        };
                        let mut touched = std::collections::BTreeSet::new();
                        for change in &run.changes {
                            let Change::Set(k, field, _) = &change.change else {
                                return Ok(None);
                            };
                            let def = &plan.relations[&k.relation];
                            if def.scope != Scope::PerSpace
                                || def.fields[field].storage != StorageClass::Column
                                || change.text.is_some()
                                || *k != client::session_key(d.instance, k.relation, 0)
                            {
                                return Ok(None);
                            }
                            touched.insert(k.clone());
                        }
                        apply_rows(&mut snap.world, &run.changes, &[]);
                        let mut writes = vec![];
                        let mut classes = LabelStore::open(store)
                            .map_err(|_| binding::Error::Format("missing tool labels"))?;
                        for k in touched {
                            let relation = commonfabric_core_store::schema::RelationKey {
                                lineage: plan.header.lineage,
                                relation: k.relation,
                            };
                            let id = *k.id.as_bytes();
                            let mut row = store
                                .reader()?
                                .read(|s| s.get(relation, &id))?
                                .unwrap_or_else(|| binding::Row {
                                    id,
                                    owner: d.instance,
                                    partition: 0,
                                    issuer: None,
                                    labels: binding::RowLabels::default(),
                                    expiry: None,
                                    version: 0,
                                    occurrence: None,
                                    fields: Map::new(),
                                    field_labels: Map::new(),
                                    reference_labels: Map::new(),
                                    visibility: Map::new(),
                                });
                            let current = &snap.world.rows[&k];
                            if row.owner != d.instance || current.existence != self.labels.public()
                            {
                                return Ok(None);
                            }
                            for (&field, v) in &current.fields {
                                let ty = plan.relations[&k.relation].fields[&field].ty.ty;
                                let Ok(encoded) = client::encode_field(&plan, ty, v) else {
                                    return Ok(None);
                                };
                                let shape = self
                                    .labels
                                    .resolve(&v.label)
                                    .map_err(|_| binding::Error::Format("invalid tool field"))?;
                                let class = match classes.find_class(shape) {
                                    Some(id) => id,
                                    None => classes
                                        .write(store, |tx| tx.intern_class_shape(shape))
                                        .map_err(|_| {
                                            binding::Error::Format("cannot store tool label")
                                        })?,
                                };
                                row.fields.insert(field.0, encoded);
                                row.field_labels.insert(field.0, class);
                            }
                            row.visibility = store
                                .indexes(relation)?
                                .into_iter()
                                .map(|i| (i, row.labels.existence))
                                .collect();
                            writes.push((relation, row));
                        }
                        Ok(Some(dialog::ToolResult {
                            writes,
                            text,
                            label: output,
                        }))
                    },
                )
                .map_err(debug)?;
            if report.is_none_or(|r| r.accepted != 1) {
                return Err("tool commit refused".into());
            }
            follow = true;
        }
        if follow {
            let target = EventTarget {
                instance: d.instance,
                handler: d.rule,
                owning_row: None,
            };
            let queued = event(&mut self.store, self.time, d.principal, d.plan, target)?;
            d.run_compiled(
                &mut self.store.0,
                &OutboxCheck {
                    sinks: &self.effects.sinks,
                    subject: did,
                },
                queued,
                dialog::Command::Generate(&model, prompt),
                &mut |_, _, _, _, _| Ok(None),
            )
            .map_err(debug)?;
        }
        self.effects.dialogs.insert(key, d);
        Ok(())
    }
}

use commonfabric_core_exec::runtime::{Change, apply_rows};
use commonfabric_core_store::binding;
