//! A harness claims the request in the outbox of the space that asked.

use super::*;
use crate::auth::hex;
use commonfabric_core_kernel::{IntegrityAtom, Label, LabelDictionary};
use commonfabric_core_store::{events::reserved_bound, space::leases::Phase};

/// The request of an `agent` call, as the outbox keeps it for the harness.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct AgentPayload {
    /// Number of rule firings through this request (VIEW-70).
    #[serde(default)]
    pub hops: u32,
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
    hops: u32,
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
        hops,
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

impl Registry {
    pub(crate) fn is_harness(&self, sink: &SinkId) -> bool {
        *sink == service_id(AGENTS, "agent", None)
    }
}

impl OutboxDispatcher {
    /// The reservation and the lease have the same durable key. Recovery can
    /// repeat either step, including after the holder has stored its result.
    pub(super) fn agent(&mut self, mut request: Request, now: i64) -> HostResult<bool> {
        let check = OutboxCheck { sinks: &self.sinks };
        let id = request.request_id;
        let lease = self
            .outbox
            .store()
            .read(|s| s.lease(request.principal, id))?;
        // A committed answer or cancellation is already an outcome. Only
        // opening or continuing a lease would send work to the harness.
        let terminal = lease.as_ref().is_some_and(|lease| {
            matches!(
                lease.phase,
                Phase::Settled | Phase::Canceled | Phase::Removed
            )
        });
        if !terminal && let Err(reason) = check.verify(self.outbox.store(), &request, now) {
            self.outbox
                .settle(&request, OutboxResponse::Error(reason))?;
            self.requests_changed = true;
            return Ok(true);
        }
        if request.state == State::Pending {
            self.outbox.reserve(&request, now)?;
            request.attempt += 1;
            request.state = State::Reserved;
        }
        let response = match lease {
            None => {
                crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
                if !self.outbox.store_mut().write(|w| w.open_lease(id))? {
                    return Err("The reserved request has no lease".into());
                }
                self.requests_changed = true;
                return Ok(true);
            }
            Some(lease) => match lease.phase {
                Phase::Waiting => return Ok(false),
                Phase::Claimed => {
                    // The clock alone can change the visible state to waiting.
                    self.requests_changed |= lease.until_ms <= now;
                    return Ok(false);
                }
                Phase::Canceled | Phase::Removed => OutboxResponse::Error(Failure::Canceled),
                Phase::Settled => match lease.result {
                    Some(bytes)
                        if self
                            .sinks
                            .get(&request.sink_id)
                            .is_some_and(|sink| bytes.len() <= sink.max_response_bytes) =>
                    {
                        OutboxResponse::Ok(bytes)
                    }
                    _ => OutboxResponse::Error(Failure::Decode),
                },
            },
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
        self.requests_changed = true;
        Ok(true)
    }

    /// A reserved row waits for a worker event. Holding the space writer
    /// across that wait would prevent the worker from submitting its result.
    pub(crate) fn waiting_for_workers(
        &self,
        registry: &Registry,
        now: i64,
        deadline: &mut Option<i64>,
    ) -> HostResult<bool> {
        *deadline = None;
        for id in self.outbox.ready()? {
            if self.active.contains_key(&id) {
                continue;
            }
            let Some(r) = self.outbox.request(id)? else {
                return Ok(false);
            };
            let gone = !registry.specs().contains_key(&r.sink_id);
            if !gone {
                if r.state != State::Reserved || !registry.is_harness(&r.sink_id) || r.canceled {
                    return Ok(false);
                }
                // A turn can run out of time before it reaches a committed
                // answer or opens the lease of a recovered reservation.
                let lease = self.outbox.store().read(|s| s.lease(r.principal, id))?;
                let Some(lease) = lease else {
                    return Ok(false);
                };
                match lease.phase {
                    Phase::Claimed if lease.until_ms > now => {
                        *deadline =
                            Some(deadline.map_or(lease.until_ms, |d| d.min(lease.until_ms)));
                    }
                    Phase::Claimed | Phase::Waiting => {}
                    _ => return Ok(false),
                }
            }
            *deadline = Some(deadline.map_or(r.expires_at_ms, |d| d.min(r.expires_at_ms)));
        }
        Ok(true)
    }

    /// Resumes admission after the space writer has served other events.
    pub(crate) fn resume_writer(&mut self, store: Store, previous: u64) -> HostResult<Store> {
        if reserved_bound(&store)? == previous {
            return Ok(std::mem::replace(self.store_mut(), store));
        }
        let (bound, append) = journal(&store)?;
        let admission = EventAdmission::open(store, Default::default(), bound, append)?;
        Ok(self.outbox.resume(admission))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_exec::RowKey;
    use commonfabric_core_exec::{Datum, Reference, Value as V};
    use commonfabric_core_ir::{
        identity::Id,
        plan::{RelationId, Text},
    };
    use commonfabric_core_store::events::{EventTarget, PrincipalId};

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
        let next = dispatcher.outbox.admission_mut().reserve_internal(
            principal,
            EventTarget {
                instance,
                handler: 2,
                owning_row: Some([3; 32]),
            },
        )?;
        assert!(next.ingress() > floor);
        assert!(reserved_bound(dispatcher.outbox().store())? >= next.ingress());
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
            assert!(agent_bytes(&request, &labels, [1; 32], &[], 3, true).is_none());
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
            let bytes = agent_bytes(&payload, &labels, [1; 32], &presses, 3, true).unwrap();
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
        let bytes = agent_bytes(&payload, &labels, space, &[], 3, true).unwrap();
        let task = AgentPayload::decode(&bytes).unwrap();
        assert_eq!(task.hops, 3);
        let mut older: serde_json::Value = serde_json::from_slice(&bytes[1..]).unwrap();
        older.as_object_mut().unwrap().remove("hops");
        let mut bytes = vec![2];
        serde_json::to_writer(&mut bytes, &older).unwrap();
        assert_eq!(AgentPayload::decode(&bytes).unwrap().hops, 0);
        assert_eq!(
            task.inputs["task"],
            serde_json::json!({
                "space": did(&space), "row": hex(&[3;32]), "relation": 42
            })
        );
        assert!(task.parts[0].1.confidentiality.is_empty());
    }
}
