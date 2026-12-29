//! A harness delivery is a local row insertion. The request ID is also
//! the row key, so recovery can resume a reservation after either commit.

use super::*;
use crate::{
    auth::hex,
    directory::system::REQUESTS,
    protocol::{ReasonClass, Unsupported},
};
use commonfabric_core_exec::{RowKey, World, runtime::Destination};
use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldId, RelationId},
};
use commonfabric_core_kernel::{IntegrityAtom, Label, LabelDictionary, can_write};
use commonfabric_core_store::{
    binding::{Row, RowLabels},
    events::{
        Admission, AdmittedEvent, EventTarget, InternalEvent, PrincipalId, pending_internal,
        reserved_bound,
    },
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument},
    schema::{RelationKey, Value},
    sequencer::{BatchOptions, EventOverlay, OverlayView, Sequencer},
};

/// The destination is a local instance of the bundled requests plan.
/// Workers sign requests on behalf of the originating person.
pub struct Harness {
    pub instance: [u8; 32],
    pub workers: BTreeSet<[u8; 32]>,
    pub max_lease_ms: u64,
}

impl Harness {
    /// Limits each claim or renewal to five minutes by default.
    pub fn new(instance: [u8; 32], workers: BTreeSet<[u8; 32]>) -> Self {
        Self {
            instance,
            workers,
            max_lease_ms: 300_000,
        }
    }
}

pub(crate) fn requests() -> RelationKey {
    RelationKey {
        lineage: REQUESTS.plan.header.lineage,
        relation: RelationId(
            REQUESTS.compiled.updated_lock.relations.active
                [&format!("{}.requests", REQUESTS.compiled.root)],
        ),
    }
}

fn requester(principal: PrincipalId) -> Value {
    Value::Opaque(
        commonfabric_core_ir::plan::Text::from(did(&principal.0).as_str())
            .index_key()
            .to_vec(),
    )
}

/// The request of an `agent` call, as the outbox keeps it for the harness.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct AgentPayload {
    #[serde(default)]
    pub unbounded: bool,
    pub parts: Vec<(String, Label)>,
    pub tools: Vec<String>,
    pub profile: String,
    pub progress: bool,
    pub schema: serde_json::Value,
    pub inputs: BTreeMap<String, serde_json::Value>,
}

impl AgentPayload {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes.strip_prefix(&[2])?).ok()
    }

    /// The task of any request for a harness. An effect with a plain text asks
    /// with a prompt of one part, and names no profile and no schema. `asked`
    /// is the label of the request.
    pub(crate) fn of(request: &Request, asked: &Label) -> Option<Self> {
        let (kind, text) = request.payload_bytes.split_first()?;
        if *kind > 1 {
            return Self::decode(&request.payload_bytes);
        }
        let author = (*kind == 1).then(|| IntegrityAtom::AuthoredBy {
            sender: did(&request.principal.0),
            message_id: None,
        });
        let label = Label {
            confidentiality: asked.confidentiality.clone(),
            integrity: author.into_iter().collect(),
        };
        // A stored text can hold unpaired surrogates, which no JSON has.
        let text = commonfabric_core_ir::plan::Text::from_index_key(text).ok()?;
        let text = String::from_utf16_lossy(&text.to_utf16());
        Some(Self {
            parts: vec![(text, label)],
            ..Self::default()
        })
    }
}

/// Only a host constructs this envelope, from the admitted typed event. A text
/// is a command only for a chain that one of its own `presses` began. For a
/// later chain it is background (LABEL-129).
pub fn agent_bytes(
    payload: &commonfabric_core_exec::Datum,
    labels: &LabelDictionary,
    space: [u8; 32],
    presses: &[String],
    unbounded: bool,
) -> Option<Vec<u8>> {
    use commonfabric_core_exec::{Datum, Reference, Value as V};
    let V::Record(fields) = &*payload.value else {
        return None;
    };
    let field = |id| fields.get(&id).map(|v| &*v.value);
    let string = |v: &V| {
        if let V::Text(t) = v {
            String::from_utf16(&t.to_utf16()).ok()
        } else {
            None
        }
    };
    let V::Array(parts) = field(0)? else {
        return None;
    };
    let V::Array(tools) = field(1)? else {
        return None;
    };
    let V::Bool(progress) = field(3)? else {
        return None;
    };
    let trigger = labels.resolve(&payload.label).ok()?;
    if parts.is_empty() || !trigger.exchange_units().is_empty() {
        return None;
    }
    let parts = parts
        .iter()
        .map(|v: &Datum| {
            let label = labels.resolve(&v.label).ok()?;
            label.exchange_units().is_empty().then_some(())?;
            Some((
                string(&v.value)?,
                Label {
                    // VIEW-68 applies to the firing. Authorship belongs to
                    // the bytes of this part alone (AGENT-50).
                    confidentiality: label.join(trigger).confidentiality().to_vec(),
                    integrity: {
                        let mut claims = label.integrity().to_vec();
                        claims.retain(|claim| match claim {
                            IntegrityAtom::PromptSlotBound(c) => presses.contains(&c.event_id),
                            _ => true,
                        });
                        claims
                    },
                },
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut inputs = BTreeMap::new();
    for i in (5..fields.len() as u32).step_by(2) {
        let name = string(field(i)?)?;
        let reference = match field(i + 1)? {
            V::Reference(Reference::Row(row)) => {
                serde_json::json!({"row":hex(row.id.as_bytes()),"relation":row.relation.0,"space":did(&space)})
            }
            V::Reference(Reference::Handle(id)) => {
                serde_json::json!({"instance":hex(id.as_bytes())})
            }
            V::Record(pair) => {
                let V::Int(relation) = &*pair.get(&0)?.value else {
                    return None;
                };
                let path = string(&pair.get(&1)?.value)?;
                serde_json::json!({"collection":relation,"path":path})
            }
            V::Int(relation) => serde_json::json!({"collection":relation,"path":name}),
            _ => return None,
        };
        inputs.insert(name, reference);
    }
    let task = AgentPayload {
        unbounded,
        parts,
        tools: tools
            .iter()
            .map(|v| string(&v.value))
            .collect::<Option<_>>()?,
        profile: string(field(2)?)?,
        progress: *progress,
        schema: serde_json::from_str(&string(field(4)?)?).ok()?,
        inputs,
    };
    let mut bytes = vec![2];
    serde_json::to_writer(&mut bytes, &task).ok()?;
    Some(bytes)
}

/// Whether the requester, and no worker, sends this queue verb.
pub(crate) fn ends_request(verb: u32) -> bool {
    verb == REQUESTS.verb("cancel") || verb == REQUESTS.verb("remove")
}

/// Whether the originating row has received this request's response.
fn answered(store: &Store, request: &Request) -> HostResult<bool> {
    if matches!(
        request.state,
        State::Pending | State::Reserved | State::Sent
    ) {
        return Ok(false);
    }
    let target = EventTarget {
        instance: request.binding.instance,
        handler: request.binding.handler,
        owning_row: request.binding.owning_row,
    };
    Ok(!store.reader()?.read(pending_internal)?.iter().any(|p| {
        p.event.target() == target
            && p.event.principal() == request.principal
            && p.causing_batch == Some(request.batch)
    }))
}

/// The single row covered by a verified harness reservation.
#[derive(Clone)]
pub(crate) struct RequestWrite {
    pub row: RowKey,
    response: Label,
}

impl RequestWrite {
    /// RULING-PENDING(IDENT-26) Resolve the mutable fields' floor and ceiling
    /// for this invocation only. Sink integrity stays on the request itself.
    /// The row's existence has the response's confidentiality, so its removal
    /// can depend on the same fields.
    pub(crate) fn bind(&self, world: &mut World, labels: &mut LabelDictionary) -> Option<()> {
        let relation = self.row.relation;
        let fields = &REQUESTS.compiled.updated_lock.fields[&relation.0].active;
        let label = labels
            .intern(Label {
                confidentiality: self.response.confidentiality.clone(),
                ..Default::default()
            })
            .ok()?;
        for name in [
            "claimant",
            "claimants",
            "claimedAt",
            "leaseUntil",
            "milestone",
            "status",
            "result",
        ] {
            let field = FieldId(fields[name]);
            *world.field_labels.get_mut(&(relation, field))? = label.clone();
            world
                .destinations
                .get_mut(&Destination::Field(relation, field))?
                .ceiling = label.clone();
        }
        world
            .destinations
            .get_mut(&Destination::Membership(relation))?
            .ceiling = label;
        Some(())
    }
}

impl Registry {
    /// Delivers the requests of the effects with this `name` to a recoverable,
    /// single-insert queue. Without a queue, a request for an agent is refused.
    pub fn register_harness(
        &mut self,
        name: &str,
        lifetime: Duration,
        spec: SinkSpec,
        target: Harness,
    ) -> HostResult<()> {
        if spec.repeatable
            || !spec.idempotent
            || spec.integrity.is_empty()
            || spec.integrity.iter().any(IntegrityAtom::is_of_one_value)
            || target.workers.is_empty()
            || !(1..=9_007_199_254_740_991).contains(&target.max_lease_ms)
            || self.harness_target(target.instance).is_some()
        {
            return Err("Invalid harness binding".into());
        }
        let id = spec.sink_id;
        self.name(name, lifetime, spec)?;
        self.harnesses.insert(id, target);
        Ok(())
    }

    pub(crate) fn harness_target(&self, instance: [u8; 32]) -> Option<&Harness> {
        self.harnesses.values().find(|q| q.instance == instance)
    }

    /// An otherwise authorized worker still needs a live reservation in
    /// this queue. A stale row alone cannot authorize a result.
    ///
    /// A requester's `cancel` and `remove` need only their own row, because
    /// the reservation can expire while the row still waits. Removal waits
    /// for the originating row to receive its response.
    pub(crate) fn open_request(
        &self,
        store: &Store,
        actor: PrincipalId,
        floor: Option<&Label>,
        instance: [u8; 32],
        verb: u32,
        arguments: &[u8],
    ) -> HostResult<Result<RequestWrite, ReasonClass>> {
        let lock = &REQUESTS.compiled.updated_lock;
        let verbs = lock.verb_fields();
        let Some(names) = verbs.get(&verb) else {
            return Ok(Err(ReasonClass::Unsupported(Unsupported::AgentQueue)));
        };
        let Some(args) = commonfabric_core_abi::space::read_arguments(arguments) else {
            return Ok(Err(ReasonClass::Invalid));
        };
        let argument = |name: &str| {
            names
                .iter()
                .position(|field| field == name)
                .and_then(|slot| args.get(&(slot as u32)))
        };
        let Some(Value::Text(key)) = argument("requestId") else {
            return Ok(Err(ReasonClass::Invalid));
        };
        let Some(id) = std::str::from_utf8(key)
            .ok()
            .and_then(crate::auth::decode_hex)
        else {
            return Ok(Err(ReasonClass::Invalid));
        };
        let Some(request) = Outbox::lookup(store, id)? else {
            return Ok(Err(ReasonClass::NotFound));
        };
        let Some(target) = self.harnesses.get(&request.sink_id) else {
            return Ok(Err(ReasonClass::NotFound));
        };
        if target.instance != instance || request.principal != actor {
            return Ok(Err(ReasonClass::NotFound));
        }
        if verb == REQUESTS.verb("claim") || verb == REQUESTS.verb("renew") {
            let lease = match argument("leaseMs") {
                None => 30_000.0,
                Some(Value::Number(bits)) => f64::from_bits(*bits),
                _ => return Ok(Err(ReasonClass::Invalid)),
            };
            if !(lease > 0.0 && lease <= target.max_lease_ms as f64) {
                return Ok(Err(ReasonClass::Invalid));
            }
        }
        // RULING-PENDING(IDENT-26) A run with no declared ceiling may
        // raise its result and milestones to the actual conversation.
        let mut response = request.binding.response_label.clone();
        if let Some(floor) = floor
            && (verb == REQUESTS.verb("recordResult") || verb == REQUESTS.verb("recordProgress"))
            && AgentPayload::decode(&request.payload_bytes).is_some_and(|task| task.unbounded)
        {
            response.confidentiality = commonfabric_core_kernel::join_confidentiality(
                &response.confidentiality,
                &floor.confidentiality,
            );
        }
        let own = ends_request(verb);
        if !own && request.state != State::Reserved {
            return Ok(Err(ReasonClass::Unsupported(Unsupported::AgentQueue)));
        }
        if floor.is_some_and(|bound| !can_write(bound, &response)) {
            return Ok(Err(ReasonClass::Policy));
        }
        let relation = requests();
        let fields = &lock.fields[&relation.relation.0].active;
        let Some(row) = store.reader()?.read(|s| s.get(relation, &id))? else {
            return Ok(Err(ReasonClass::NotFound));
        };
        if row.owner != instance
            || row.fields.get(&fields["requestId"]) != argument("requestId")
            || row.fields.get(&fields["requester"]) != Some(&requester(actor))
        {
            return Ok(Err(ReasonClass::NotFound));
        }
        let check = OutboxCheck { sinks: &self.specs };
        if own {
            // `harness` inserts a missing row while its request is reserved,
            // and the response reads the result's label from this row.
            let ended = [
                Value::text(&"completed".into()),
                Value::text(&"canceled".into()),
            ]
            .iter()
            .any(|v| row.fields.get(&fields["status"]) == Some(v));
            if verb == REQUESTS.verb("remove") && ended && !answered(store, &request)? {
                return Ok(Err(ReasonClass::Unavailable));
            }
        } else if check
            .verify(store, &request, crate::lifecycle::now() as i64)
            .is_err()
        {
            return Ok(Err(ReasonClass::Policy));
        }
        Ok(Ok(RequestWrite {
            row: RowKey {
                relation: relation.relation,
                id: Id::from_bytes(id),
            },
            response,
        }))
    }

    pub(crate) fn harness_queue(&self, sink: &SinkId) -> Option<[u8; 32]> {
        self.harnesses.get(sink).map(|h| h.instance)
    }

    pub(crate) fn is_harness(&self, sink: &SinkId) -> bool {
        self.harnesses.contains_key(sink)
    }
}

impl OutboxDispatcher {
    /// A reserved row waits for a worker event. Holding the space writer
    /// across that wait would prevent the worker from submitting its result.
    pub(crate) fn waiting_for_workers(
        &self,
        registry: &Registry,
        deadline: &mut Option<i64>,
    ) -> HostResult<bool> {
        *deadline = None;
        for id in self.outbox.ready()? {
            let Some(r) = self.outbox.request(id)? else {
                return Ok(false);
            };
            let gone = !registry.specs().contains_key(&r.sink_id);
            if !gone && (r.state != State::Reserved || !registry.is_harness(&r.sink_id)) {
                return Ok(false);
            }
            *deadline = Some(deadline.map_or(r.expires_at_ms, |d| d.min(r.expires_at_ms)));
        }
        Ok(true)
    }

    pub(crate) fn take_publications(&mut self) -> BTreeSet<[u8; 32]> {
        std::mem::take(&mut self.publications)
    }

    /// Resumes admission before a tick can deliver a harness request, its
    /// notice, or a connector reply. Active channels retain their attempts.
    pub(crate) fn resume_writer(&mut self, store: Store, previous: u64) -> HostResult<Store> {
        if reserved_bound(&store)? == previous {
            return Ok(std::mem::replace(self.store_mut(), store));
        }
        let (bound, append) = journal(&store)?;
        let admission = EventAdmission::open(store, Default::default(), bound, append)?;
        Ok(self.outbox.resume(admission))
    }

    fn admit_harness(
        &mut self,
        principal: PrincipalId,
        instance: [u8; 32],
        id: RequestId,
        now: i64,
    ) -> HostResult<(AdmittedEvent, InternalEvent)> {
        let Admission::New(entry) = self.outbox.admission_mut().admit(
            principal,
            EventTarget {
                instance,
                handler: u32::MAX,
                owning_row: Some(id),
            },
            None,
            now,
            now,
        )?
        else {
            return Err("Missing harness admission".into());
        };
        let notice = self.outbox.admission_mut().reserve_internal(
            principal,
            EventTarget {
                instance,
                handler: super::NOTICE,
                owning_row: Some(id),
            },
        )?;
        Ok((entry, notice))
    }

    /// Advances an agent request. Returns `false` if the request only waits for
    /// its worker.
    pub(super) fn harness(
        &mut self,
        target: &Harness,
        mut request: Request,
        now: i64,
    ) -> HostResult<bool> {
        let check = OutboxCheck { sinks: &self.sinks };
        if let Err(reason) = check.verify(self.outbox.store(), &request, now) {
            self.outbox
                .settle(&request, OutboxResponse::Error(reason))?;
            return Ok(true);
        }
        let id = request.request_id;
        let pattern = &*REQUESTS;
        let relation = requests();
        let fields = &pattern.compiled.updated_lock.fields[&relation.relation.0].active;
        let mut reader = self.outbox.store().reader()?;
        let installation = reader.read(|s| s.instance(Id::from_bytes(target.instance)))?;
        let task = AgentPayload::decode(&request.payload_bytes);
        if !installation.is_some_and(|i| i.plan == pattern.hash() && i.lineage == relation.lineage)
            || task.is_none()
                && !matches!(request.payload_bytes.split_first(), Some((0 | 1, text)) if commonfabric_core_ir::plan::Text::from_index_key(text).is_ok())
        {
            self.outbox
                .settle(&request, OutboxResponse::Error(Failure::Destination))?;
            return Ok(true);
        }
        let reserving = request.state == State::Pending;
        if reserving {
            self.outbox.reserve(&request, now)?;
            request.attempt += 1;
            request.state = State::Reserved;
            crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
        }
        let text = |s: &str| Value::text(&s.into());
        if let Some(row) = reader.read(|s| s.get(relation, &id))? {
            if row.owner != target.instance
                || row.fields.get(&fields["requestId"]) != Some(&text(&hex(&id)))
            {
                return Err("Inconsistent harness request".into());
            }
            if row.fields.get(&fields["requester"]) != Some(&requester(request.principal)) {
                self.outbox
                    .settle(&request, OutboxResponse::Error(Failure::Destination))?;
                return Ok(true);
            }
            let status = row.fields.get(&fields["status"]);
            if status == Some(&text("canceled")) {
                self.outbox
                    .settle(&request, OutboxResponse::Error(Failure::Canceled))?;
                return Ok(true);
            }
            if status != Some(&text("completed")) {
                return Ok(reserving);
            }
            let response = match row.fields.get(&fields["result"]) {
                Some(Value::Text(bytes))
                    if bytes.len() <= self.sinks[&request.sink_id].max_response_bytes =>
                {
                    OutboxResponse::Ok(bytes.clone())
                }
                _ => OutboxResponse::Error(Failure::Decode),
            };
            self.outbox.record(
                &request,
                Egress {
                    response,
                    recorded_at_ms: now,
                    retry: false,
                },
            )?;
            crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
            recover(&mut self.outbox, id, &self.sinks)?;
            return Ok(true);
        }

        let mut labels = LabelStore::open(self.outbox.store())?;
        let mut prompt = Label {
            confidentiality: request.binding.response_label.confidentiality.clone(),
            ..Default::default()
        };
        if request.payload_bytes[0] == 1 {
            prompt.integrity.push(IntegrityAtom::AuthoredBy {
                sender: did(&request.principal.0),
                message_id: None,
            });
        }
        let (stamp, prompt_class, mutable) = labels.write(self.outbox.store_mut(), |tx| {
            Ok((
                tx.intern_class(request.binding.response_label.clone())?,
                tx.intern_class(prompt)?,
                tx.intern_class(Label {
                    confidentiality: request.binding.response_label.confidentiality.clone(),
                    ..Default::default()
                })?,
            ))
        })?;
        let (entry, notice) = self.admit_harness(request.principal, target.instance, id, now)?;
        let mut event = entry.queue(
            pattern.hash().0,
            vec![LoggedArgument {
                value: id.to_vec(),
                label: stamp,
            }],
            None,
            now,
            id,
        );
        let mut values = vec![
            ("requestId", text(&hex(&id))),
            ("requester", requester(request.principal)),
            ("claimants", Value::Array(vec![])),
            (
                "prompt",
                task.as_ref().map_or_else(
                    || Value::Text(request.payload_bytes[1..].to_vec()),
                    |a| {
                        text(
                            &a.parts
                                .iter()
                                .map(|p| p.0.as_str())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        )
                    },
                ),
            ),
            ("status", text("pending")),
            ("leaseUntil", Value::number(0.0)),
            ("claimedAt", Value::number(0.0)),
            ("result", text("")),
        ];
        if let Some(mut a) = task {
            for reference in a.inputs.values_mut() {
                if reference.get("collection").is_some() {
                    reference["instance"] = serde_json::json!(hex(&request.binding.instance));
                }
            }
            let ceiling = Label {
                confidentiality: request.binding.response_label.confidentiality.clone(),
                ..Default::default()
            };
            values.extend([
                ("promptParts", text(&serde_json::to_string(&a.parts)?)),
                ("inputs", text(&serde_json::to_string(&a.inputs)?)),
                ("profile", text(&a.profile)),
                ("progress", Value::Bool(a.progress)),
                ("tools", text(&serde_json::to_string(&a.tools)?)),
                (
                    "readCeiling",
                    if a.unbounded {
                        text("")
                    } else {
                        text(&serde_json::to_string(&ceiling)?)
                    },
                ),
                ("resultSchema", text(&a.schema.to_string())),
            ]);
        }
        let row = Row {
            id,
            owner: target.instance,
            partition: 0,
            issuer: None,
            labels: RowLabels {
                declared: stamp,
                derived: stamp,
                integrity: stamp,
                existence: stamp,
                link: stamp,
            },
            expiry: None,
            version: 0,
            occurrence: Some(event.ingress.to_be_bytes().to_vec()),
            field_labels: values
                .iter()
                .map(|(name, _)| {
                    (
                        fields[*name],
                        match *name {
                            "prompt" => prompt_class,
                            "requestId" | "requester" | "promptParts" | "readCeiling"
                            | "inputs" | "tools" | "profile" | "progress" | "resultSchema" => stamp,
                            _ => mutable,
                        },
                    )
                })
                // The runtime materializes a labeled absent optional as undefined.
                .chain([
                    (fields["claimant"], mutable),
                    (fields["milestone"], mutable),
                ])
                .collect(),
            fields: values
                .into_iter()
                .map(|(name, v)| (fields[name], v))
                .collect(),
            reference_labels: Default::default(),
            visibility: self
                .outbox
                .store()
                .indexes(relation)?
                .into_iter()
                .map(|index| (index, stamp))
                .collect(),
        };
        let firing = commonfabric_core_store::sequencer::RuleFiring {
            source_ingress: event.ingress,
            rule: super::NOTICE,
            ingress: notice.ingress(),
            principal: notice.principal().0,
            target: notice.target().encode(),
        };
        let mut seq = Sequencer::open(self.outbox.store_mut(), Default::default())?;
        let time = now.max(seq.coarse_time_ms());
        event.admitted_at_ms = time;
        let report = seq.submit(
            vec![event],
            &mut |_: &_, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.rule_firings.push(firing.clone());
                overlay.upserts.push((relation, row.clone()));
                Ok(overlay)
            },
            BatchOptions {
                coarse_time_ms: time,
                ..Default::default()
            },
        )?;
        if report.changed.is_empty() {
            return Err("Harness row refused".into());
        }
        self.publications.insert(target.instance);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_exec::{Datum, Reference, Value as V};
    use commonfabric_core_ir::plan::Text;

    #[test]
    fn harness_admission_skips_the_block_allocated_during_connector_suspension() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().join("space.sqlite"))?;
        let mut dispatcher = OutboxDispatcher::open(store, Default::default())?;
        let principal = PrincipalId([1; 32]);
        let instance = [2; 32];
        let previous = reserved_bound(dispatcher.outbox().store())?;
        let store = std::mem::replace(dispatcher.store_mut(), Store::open_in_memory()?);
        let (bound, append) = journal(&store)?;
        let mut writer = EventAdmission::open(store, Default::default(), bound, append)?;
        let other = writer.reserve_internal(
            principal,
            EventTarget {
                instance,
                handler: 1,
                owning_row: None,
            },
        )?;
        let floor = reserved_bound(writer.store())?;
        assert!(floor >= other.ingress() && other.ingress() > previous);
        let _spare = dispatcher.resume_writer(writer.into_store(), previous)?;
        let (entry, notice) = dispatcher.admit_harness(principal, instance, [3; 32], 100)?;
        assert!(entry.ingress() > floor);
        assert!(notice.ingress() > entry.ingress());
        assert!(reserved_bound(dispatcher.outbox().store())? >= notice.ingress());
        Ok(())
    }

    #[test]
    fn refuses_empty_prompts_and_triggers_with_exchange_units() {
        use commonfabric_core_kernel::{Atom, ExchangeUnit, FactoredLabel};

        let mut labels = LabelDictionary::new();
        let unit = ExchangeUnit::new(vec![vec![Atom::User("Ana".into())]], vec![], vec![]).unwrap();
        let trigger = labels
            .intern(FactoredLabel::new(Label::default(), vec![unit]).unwrap())
            .unwrap();
        let datum = |v| Datum::new(v, labels.public());
        let text = |v: &str| datum(V::Text(Text::from(v)));
        let payload = |parts, label| {
            Datum::new(
                V::Record(
                    [
                        (0, datum(V::Array(parts))),
                        (1, datum(V::Array(vec![]))),
                        (2, text("")),
                        (3, datum(V::Bool(false))),
                        (4, text("{}")),
                    ]
                    .into(),
                ),
                label,
            )
        };
        for request in [
            payload(vec![], labels.public()),
            payload(vec![text("Summarize")], trigger),
        ] {
            assert!(agent_bytes(&request, &labels, [1; 32], &[], true).is_none());
        }
    }

    #[test]
    fn the_evidence_of_a_press_reaches_only_a_run_that_it_began() {
        use commonfabric_core_kernel::{CommandCapture, FactoredLabel};

        let mut labels = LabelDictionary::new();
        let author = IntegrityAtom::AuthoredBy {
            sender: "did:ada".into(),
            message_id: None,
        };
        let press = IntegrityAtom::PromptSlotBound(Box::new(CommandCapture {
            kernel_name: "commonfabric-server".into(),
            subject: "did:ada".into(),
            surface: "bakery".into(),
            event_id: "e1".into(),
            value_digest: [2; 32],
        }));
        let label = Label {
            confidentiality: vec![],
            integrity: vec![author.clone(), press.clone()],
        };
        let label = labels
            .intern(FactoredLabel::new(label, vec![]).unwrap())
            .unwrap();
        let datum = |v| Datum::new(v, labels.public());
        let text = |v: &str| V::Text(Text::from(v));
        let payload = datum(V::Record(
            [
                (
                    0,
                    datum(V::Array(vec![Datum::new(text("Order rye"), label)])),
                ),
                (1, datum(V::Array(vec![]))),
                (2, datum(text(""))),
                (3, datum(V::Bool(false))),
                (4, datum(text("{}"))),
            ]
            .into(),
        ));
        let claims = |presses: &[&str]| {
            let presses: Vec<_> = presses.iter().map(|press| press.to_string()).collect();
            let bytes = agent_bytes(&payload, &labels, [1; 32], &presses, true).unwrap();
            let mut task = AgentPayload::decode(&bytes).unwrap();
            task.parts.remove(0).1.integrity
        };
        assert_eq!(claims(&[]), std::slice::from_ref(&author));
        assert_eq!(claims(&["e2"]), std::slice::from_ref(&author));
        let began = claims(&["e2", "e1"]);
        assert!(
            began.contains(&author) && began.contains(&press),
            "{began:?}"
        );
    }

    #[test]
    fn row_input_keeps_its_space_relation_and_identity_without_reading_contents() {
        let labels = LabelDictionary::new();
        let datum = |v| Datum::new(v, labels.public());
        let text = |v: &str| datum(V::Text(Text::from(v)));
        let row = RowKey {
            relation: RelationId(42),
            id: Id::from_bytes([3; 32]),
        };
        let payload = datum(V::Record(
            [
                (0, datum(V::Array(vec![text("Summarize")]))),
                (1, datum(V::Array(vec![]))),
                (2, text("")),
                (3, datum(V::Bool(false))),
                (4, text("{}")),
                (5, text("task")),
                (6, datum(V::Reference(Reference::Row(row)))),
            ]
            .into(),
        ));
        let space = [1; 32];
        let bytes = agent_bytes(&payload, &labels, space, &[], true).unwrap();
        let task = AgentPayload::decode(&bytes).unwrap();
        assert_eq!(
            task.inputs["task"],
            serde_json::json!({
                "space": did(&space), "row": hex(&[3;32]), "relation": 42
            })
        );
        assert!(task.parts[0].1.confidentiality.is_empty());
    }
}
