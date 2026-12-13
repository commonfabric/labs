//! Executes an installed verb and commits its row changes and invocation
//! receipt in a single sequencer turn.

use super::{Live, Peer, Projection, admission, owner};
use crate::{
    HostResult,
    auth::did,
    describe::verb_roles,
    directory::{CreationPolicy, views::InstancePlan},
    lifecycle::now,
    protocol::{Disposition, EventMessage, Outcome, ReasonClass, call},
    queue::rejected,
};
use commonfabric_core_exec::{
    Value,
    client::{self, BrowserSession},
    eval::Evaluator,
    runtime::{Change, apply_rows},
    space_instance::{PrincipalId, Role, SpaceInstance},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::{Admission, EventTarget},
    log::{EventOutcome, LoggedArgument},
    schema::{Index, RelationKey},
    sequencer::{BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use std::collections::BTreeMap;

impl Live {
    pub(in crate::directory) fn application_event(
        mut self,
        peer: &Peer,
        message: &EventMessage,
        settings: &CreationPolicy,
        branch: Option<u64>,
    ) -> HostResult<(Self, Outcome, bool)> {
        let actor = peer.session.principal;
        let Some((instance, installed, handler, required)) = self.authorize(peer, message, branch)
        else {
            return Ok((self, rejected(ReasonClass::Policy), false));
        };
        if !matches!(message.session_values.as_slice(), [] | [0, 0, 0, 0])
            || message.owning_row.is_some()
            || !message.dependencies.is_empty()
            || message.client_event_id.len() < 16
        {
            return Ok((self, rejected(ReasonClass::Invalid), false));
        }
        let target = EventTarget {
            instance,
            handler: message.handler,
            owning_row: None,
        };
        let lookup = |live: &Self, id| {
            live.core
                .branch_receipt(actor, id, target, &message.client_event_id)
                .map_err(|_| "Branch lookup failed")
        };
        if let Some(id) = branch
            && let Some(receipt) = lookup(&self, id)?
        {
            let mut outcome = Outcome::Receipt(receipt);
            self.filter_receipt(actor, message, &mut outcome)?;
            return Ok((self, outcome, false));
        }
        let time = (now() / 1000 * 1000) as i64;
        let Some(decision) = self.application.admission.admit(
            actor,
            target,
            branch.is_none().then(|| message.client_event_id.clone()),
            message.created_at_ms as i64,
            time,
        )?
        else {
            return Err("Missing ingress reservation".into());
        };
        let mut changed = false;
        let outcome = match decision {
            Admission::Redelivery { outcome, .. } => {
                let EventOutcome::Invocation { receipt, .. } = EventOutcome::decode(&outcome)?
                else {
                    return Err("Missing invocation receipt".into());
                };
                Outcome::Receipt(receipt)
            }
            Admission::Refused(_) => return Ok((self, rejected(ReasonClass::Expired), false)),
            Admission::InFlight { .. } => return Err("Unexpected concurrent admission".into()),
            Admission::New(entry) => {
                let mut seed = [0; 32];
                getrandom::fill(&mut seed)?;
                let queued = entry.queue(
                    installed.hash.0,
                    vec![LoggedArgument {
                        value: message.arguments.clone(),
                        label: self.application.public,
                    }],
                    message.evidence.clone(),
                    time,
                    seed,
                );
                let limits = BatchLimits::default();
                let prepared = if queued.byte_len() > limits.max_bytes {
                    Err(ReasonClass::Budget)
                } else {
                    self.run(peer, message, &installed, handler, required, &queued)
                };
                // Each admission consumes one ingress. Both writers replenish
                // the same reservation only after the durable decision.
                let (mut store, outcome) = match (prepared, installed.branch) {
                    (Err(class), _) => (self.core.into_store()?, rejected(class)),
                    (Ok(_), Some(_)) if !peer.active() => {
                        (self.core.into_store()?, rejected(ReasonClass::Policy))
                    }
                    (Ok(overlay), Some((view, mut image))) => {
                        let id = view.branch_id;
                        image.stage(&overlay);
                        image
                            .save(&self, id)
                            .map_err(|_| "Branch index write failed")?;
                        self.core
                            .branch_event(peer.session, id, queued, overlay)
                            .map_err(|_| "Branch commit failed")?;
                        // The store can refuse a proposed overlay under live floors.
                        let receipt = lookup(&self, id)?.ok_or("Missing branch receipt")?;
                        changed = matches!(
                            receipt.disposition,
                            Disposition::Committed { .. } | Disposition::Undisclosed
                        );
                        (self.core.into_store()?, Outcome::Receipt(receipt))
                    }
                    (Ok(overlay), None) => {
                        let mut store = self.core.into_store()?;
                        let (receipt, edits) =
                            commit(&mut store, peer, message, self.generation, queued, overlay)?;
                        changed = edits;
                        (store, Outcome::Receipt(receipt))
                    }
                };
                self.application.admission = admission(&mut store)?;
                self.core = SpaceInstance::open(store, settings.sender_role)?;
                settings.configure(&mut self.core);
                outcome
            }
        };
        let mut outcome = outcome;
        self.filter_receipt(actor, message, &mut outcome)?;
        Ok((self, outcome, changed))
    }

    fn filter_receipt(
        &mut self,
        actor: PrincipalId,
        m: &EventMessage,
        outcome: &mut Outcome,
    ) -> HostResult<()> {
        if let Outcome::Receipt(receipt) = outcome {
            self.application.receipts.deliver(
                actor,
                m.instance.as_slice().try_into()?,
                m.outcome_target().ok_or("Invalid invocation site")?,
                receipt,
            )?;
        }
        Ok(())
    }

    fn authorize(
        &self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
    ) -> Option<([u8; 32], InstancePlan, HandlerId, Role)> {
        let instance = m.instance.as_slice().try_into().ok()?;
        let installed = self.instance_plan(peer, instance, branch)?;
        let plan = &installed.plan;
        let verb = VerbId(m.handler);
        let export = plan.interface.verbs.get(&verb)?;
        let handler = export.handler;
        let required = verb_roles(plan)?
            .get(&verb)
            .copied()
            .unwrap_or(Role::Writer);
        if peer.verified.bounded()
            || plan.handlers.get(&handler)?.exported_verb != Some(verb)
            || peer.access(self)? < required
            || !self
                .core
                .admits_verb(peer.session.principal, Some(required))
            || !peer.verified.permits(
                plan.header.lineage.0,
                &String::from_utf16(&export.name.current.to_utf16()).ok()?,
            )
            || (peer.session.acts_for && m.evidence.is_some())
        {
            return None;
        }
        Some((instance, installed, handler, required))
    }

    fn run(
        &self,
        peer: &Peer,
        m: &EventMessage,
        installed: &InstancePlan,
        handler: HandlerId,
        required: Role,
        event: &QueuedEvent,
    ) -> Result<EventOverlay, ReasonClass> {
        let plan = &installed.plan;
        let verified =
            commonfabric_core_verify::verify_plan(plan).map_err(|_| ReasonClass::Invalid)?;
        let definition = verified
            .session_handler(handler)
            .ok_or(ReasonClass::NotFound)?;
        let instance = m
            .instance
            .as_slice()
            .try_into()
            .map_err(|_| ReasonClass::Invalid)?;
        let declined = |d| Ok(EventOverlay::new(invocation(self.generation, m, d, false)));
        if m.plan.is_some_and(|hash| hash != installed.hash.0) {
            return declined(Disposition::PlanChanged);
        }
        if m.evidence.is_some() {
            return declined(Disposition::Refused {
                reason: call::Reason::new(ReasonClass::Evidence),
            });
        }
        let Projection {
            policy,
            session,
            mut world,
            mut labels,
            positions,
            classes,
        } = self
            .projection(peer, instance, installed)
            .ok_or(ReasonClass::NotFound)?;
        let (caller, display) = policy.session(&session, 0, &labels)?;
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &verified,
            &world,
            &caller,
            &self.application.identity,
            &query_bindings,
            &authority,
        );
        let argument = commonfabric_core_abi::event_arguments(&m.arguments, &labels.public())
            .ok_or(ReasonClass::Invalid)?;
        client::event_relations(plan, definition.argument_row_type, &argument)
            .ok_or(ReasonClass::Invalid)?;
        let mut args = vec![argument];
        for &input in definition.state.values() {
            args.push(evaluator.input(input, &mut labels)?)
        }
        let (run, mut disposition) = match evaluator.invoke(
            handler,
            args,
            event.ingress,
            &mut labels,
            1_000_000,
            &display,
        ) {
            Ok(run) => run,
            Err(d) => return declined(d),
        };
        let writes = run
            .changes
            .iter()
            .map(|e| labels.resolve(&e.label))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ReasonClass::Policy)?;
        self.core.check_sender_commit(
            peer.session.principal,
            Some(required),
            writes,
            |owner, label| {
                policy
                    .session(
                        &BrowserSession {
                            id: vec![],
                            principal: did(&owner.0),
                        },
                        0,
                        &labels,
                    )
                    .is_ok_and(|(_, display)| display.allows(label))
            },
        )?;
        let mut changed = std::collections::BTreeSet::new();
        for entry in &run.changes {
            match &entry.change {
                Change::Create(key, _)
                | Change::Remove(key)
                | Change::Set(key, ..)
                | Change::MoveAfter(key, _) => {
                    changed.insert(key.clone());
                }
                _ => return Err(ReasonClass::Policy),
            }
        }
        let previous = world.row_order.clone();
        apply_rows(&mut world, &run.changes, &policy.partition.to_le_bytes());
        changed.extend(
            world
                .row_order
                .iter()
                .filter(|(k, v)| previous.get(k).map(|p| p.0) != Some(v.0))
                .map(|(k, _)| k.clone()),
        );
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let mut space = false;
        let mut user = false;
        let relation_key = |relation| RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let mut branch_rows = if let Some((view, _)) = &installed.branch {
            let clearance = crate::describe::clearance(peer.session.principal, &classes);
            let keys = changed
                .iter()
                .map(|k| (relation_key(k.relation), *k.id.as_bytes()));
            let rows = self
                .core
                .branch_rows(peer.session.principal, view.branch_id, &clearance, keys)
                .map_err(|_| ReasonClass::NotFound)?;
            Some(
                rows.into_iter()
                    .map(|(key, row)| ((key, row.id), row))
                    .collect::<BTreeMap<_, _>>(),
            )
        } else {
            None
        };
        for k in changed {
            let relation = relation_key(k.relation);
            let def = &plan.relations[&k.relation];
            let partition = match def.scope {
                Scope::PerSpace => {
                    space = true;
                    0
                }
                Scope::PerUser => {
                    user = true;
                    policy.partition
                }
                Scope::PerSession => return Err(ReasonClass::Policy),
            };
            let id = *k.id.as_bytes();
            let owner = owner(instance, peer.session.principal.0, def.scope);
            let previous = if let Some(rows) = &mut branch_rows {
                rows.remove(&(relation, id))
            } else {
                self.reader
                    .borrow_mut()
                    .read(|s| s.get(relation, &id))
                    .map_err(|_| ReasonClass::Invalid)?
            };
            if previous
                .as_ref()
                .is_some_and(|r| r.owner != owner || r.partition != partition)
            {
                return Err(ReasonClass::NotFound);
            }
            let Some(row) = world.rows.get(&k) else {
                if previous.is_some() {
                    overlay.deletes.push((relation, id))
                }
                continue;
            };
            let public = self.application.public;
            let mut stored = previous.unwrap_or_else(|| Row {
                id,
                owner,
                partition,
                issuer: matches!(def.kind, RowKind::Statement { .. })
                    .then_some(peer.session.principal.0),
                labels: binding::RowLabels {
                    declared: public,
                    derived: public,
                    existence: public,
                    link: public,
                    integrity: public,
                },
                expiry: None,
                version: 0,
                occurrence: None,
                fields: Default::default(),
                field_labels: Default::default(),
                reference_labels: Default::default(),
                visibility: Default::default(),
            });
            stored.occurrence = world
                .row_order
                .get(&k)
                .map(|(i, _)| i.to_be_bytes().to_vec());
            stored.fields.clear();
            stored.field_labels.clear();
            let class = |label: &commonfabric_core_kernel::TimedLabel| {
                classes
                    .find_class(labels.resolve(label).map_err(|_| ReasonClass::Policy)?)
                    .ok_or(ReasonClass::Policy)
            };
            stored.labels.existence = class(&row.existence)?;
            for (&field, v) in &row.fields {
                stored.field_labels.insert(field.0, class(&v.label)?);
                if !matches!(*v.value, Value::Undefined) {
                    stored.fields.insert(
                        field.0,
                        client::encode_field(plan, def.fields[&field].ty.ty, v)?,
                    );
                }
            }
            overlay.upserts.push((relation, stored));
        }
        if let Disposition::Committed {
            positions: next, ..
        } = &mut disposition
        {
            next.space = positions.space + u64::from(space || installed.branch.is_some());
            next.user = user.then(|| positions.user.unwrap_or_default() + 1);
        }
        overlay.commit_decision = invocation(self.generation, m, disposition, true);
        Ok(overlay)
    }
}

fn invocation(
    generation: u64,
    m: &EventMessage,
    disposition: Disposition,
    applied: bool,
) -> EventOutcome {
    EventOutcome::Invocation {
        receipt: Box::new(call::Outcome {
            event: Some(m.client_event_id.clone()),
            request: None,
            generation,
            disposition,
        }),
        applied,
    }
}

/// Admission and evaluation run under the directory lock. The authority
/// registry can also change independently between evaluation and commit.
fn commit(
    store: &mut Store,
    peer: &Peer,
    message: &EventMessage,
    generation: u64,
    queued: QueuedEvent,
    mut overlay: EventOverlay,
) -> HostResult<(Box<call::Outcome>, bool)> {
    let limits = BatchLimits::default();
    let time = queued.admitted_at_ms;
    for (relation, stored) in &mut overlay.upserts {
        for index in store.indexes(*relation)? {
            let label = match index {
                Index::Inverse(f) => *stored
                    .field_labels
                    .get(&f)
                    .unwrap_or(&stored.labels.existence),
                _ => stored.labels.existence,
            };
            stored.visibility.insert(index, label);
        }
    }
    let mut sequencer = Sequencer::open(store, limits)?;
    let time = time.max(sequencer.coarse_time_ms());
    let mut overlay = Some(overlay);
    let report = sequencer.submit(
        vec![queued],
        &mut |_: &QueuedEvent, _: &mut OverlayView| {
            if !peer.active() {
                return Ok(EventOverlay::new(invocation(
                    generation,
                    message,
                    Disposition::Refused {
                        reason: call::Reason::new(ReasonClass::Policy),
                    },
                    false,
                )));
            }
            Ok(overlay.take().expect("single event"))
        },
        BatchOptions {
            coarse_time_ms: time,
            ..Default::default()
        },
    )?;
    let Some((_, EventOutcome::Invocation { receipt, .. })) = report.outcomes.into_iter().next()
    else {
        return Err("Missing application receipt".into());
    };

    Ok((receipt, !report.changed.is_empty()))
}
