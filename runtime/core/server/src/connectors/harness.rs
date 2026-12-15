//! A harness delivery is a local row insertion. The request ID is also
//! the row key, so recovery can resume a reservation after either commit.

use super::*;
use crate::{auth::hex, directory::system::REQUESTS};
use commonfabric_core_ir::{identity::Id, plan::RelationId};
use commonfabric_core_kernel::{IntegrityAtom, Label};
use commonfabric_core_store::{
    binding::{Row, RowLabels},
    events::{Admission, EventTarget},
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument},
    schema::{RelationKey, Value},
    sequencer::{BatchOptions, EventOverlay, OverlayView, Sequencer},
};
use std::collections::BTreeSet;

/// The destination is a local instance of the bundled requests plan.
/// Each worker signs as its own authenticated issuer.
pub struct Harness {
    pub instance: [u8; 32],
    pub workers: BTreeSet<[u8; 32]>,
}

impl Registry {
    /// Binds a non-repeatable effect to a recoverable, single-insert queue.
    pub fn register_harness(
        &mut self,
        spec: SinkSpec,
        target: Harness,
        bindings: Vec<SinkBinding>,
    ) -> HostResult<()> {
        if spec.repeatable
            || !spec.idempotent
            || spec.integrity.is_empty()
            || spec
                .integrity
                .iter()
                .any(|a| matches!(a, IntegrityAtom::AuthoredBy { .. }))
            || target.workers.is_empty()
            || self.harness_target(target.instance).is_some()
        {
            return Err("Invalid harness binding".into());
        }
        let id = spec.sink_id;
        self.register_sites(spec, bindings)?;
        self.harnesses.insert(id, target);
        Ok(())
    }

    pub(crate) fn harness_target(&self, instance: [u8; 32]) -> Option<&Harness> {
        self.harnesses.values().find(|q| q.instance == instance)
    }

    /// An otherwise authorized worker still needs a live reservation in
    /// this queue. A stale row alone cannot authorize a result.
    pub(crate) fn open_request(
        &self,
        store: &Store,
        instance: [u8; 32],
        verb: u32,
        arguments: &[u8],
    ) -> HostResult<bool> {
        let slot = REQUESTS
            .compiled
            .updated_lock
            .verb_fields()
            .get(&verb)
            .and_then(|fields| fields.iter().position(|field| field == "requestId"))
            .ok_or("Missing harness request ID field")?;
        let Some(Value::Text(key)) = commonfabric_core_abi::space::read_arguments(arguments)
            .and_then(|mut args| args.remove(&(slot as u32)))
        else {
            return Ok(false);
        };
        let Some(id) = std::str::from_utf8(&key)
            .ok()
            .and_then(crate::auth::decode_hex)
        else {
            return Ok(false);
        };
        let Some(request) = Outbox::lookup(store, id)? else {
            return Ok(false);
        };
        let check = OutboxCheck {
            sinks: &self.specs,
            subject: did,
        };
        Ok(request.state == State::Reserved
            && self
                .harnesses
                .get(&request.sink_id)
                .is_some_and(|q| q.instance == instance)
            && check
                .verify(store, &request, crate::lifecycle::now() as i64)
                .is_ok())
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
            if r.state != State::Reserved || !registry.is_harness(&r.sink_id) {
                return Ok(false);
            }
            *deadline = Some(deadline.map_or(r.expires_at_ms, |d| d.min(r.expires_at_ms)));
        }
        Ok(true)
    }

    pub(crate) fn take_publications(&mut self) -> BTreeSet<[u8; 32]> {
        std::mem::take(&mut self.publications)
    }

    pub(super) fn harness(
        &mut self,
        target: &Harness,
        mut request: Request,
        now: i64,
    ) -> HostResult<()> {
        let check = OutboxCheck {
            sinks: &self.sinks,
            subject: did,
        };
        if let Err(reason) = check.verify(self.outbox.store(), &request, now) {
            self.outbox
                .settle(&request, OutboxResponse::Error(reason))?;
            return Ok(());
        }
        let id = request.request_id;
        let pattern = &*REQUESTS;
        let relation = RelationKey {
            lineage: pattern.plan.header.lineage,
            relation: RelationId(
                pattern.compiled.updated_lock.relations.active
                    [&format!("{}.requests", pattern.compiled.root)],
            ),
        };
        let fields = &pattern.compiled.updated_lock.fields[&relation.relation.0].active;
        let mut reader = self.outbox.store().reader()?;
        let installation = reader.read(|s| s.instance(Id::from_bytes(target.instance)))?;
        if !installation.is_some_and(|i| i.plan == pattern.hash() && i.lineage == relation.lineage)
            || !matches!(request.payload_bytes.split_first(), Some((0 | 1, text)) if commonfabric_core_ir::plan::Text::from_index_key(text).is_ok())
        {
            self.outbox
                .settle(&request, OutboxResponse::Error(Failure::Destination))?;
            return Ok(());
        }
        if request.state == State::Pending {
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
            if row.fields.get(&fields["status"]) != Some(&text("completed")) {
                return Ok(());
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
            return Ok(());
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
        let Admission::New(entry) = self.outbox.admission_mut().admit(
            request.principal,
            EventTarget {
                instance: target.instance,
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
        let event = entry.queue(
            pattern.hash().0,
            vec![LoggedArgument {
                value: id.to_vec(),
                label: stamp,
            }],
            None,
            now,
            id,
        );
        let values = [
            ("requestId", text(&hex(&id))),
            ("prompt", Value::Text(request.payload_bytes[1..].to_vec())),
            ("status", text("pending")),
            ("leaseUntil", Value::number(0.0)),
            ("claimedAt", Value::number(0.0)),
            ("result", text("")),
        ];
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
                            "requestId" => stamp,
                            _ => mutable,
                        },
                    )
                })
                // The runtime materializes a labeled absent optional as undefined.
                .chain([(fields["claimant"], mutable)])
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
        let mut seq = Sequencer::open(self.outbox.store_mut(), Default::default())?;
        let time = now.max(seq.coarse_time_ms());
        let report = seq.submit(
            vec![event],
            &mut |_: &_, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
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
        Ok(())
    }
}
