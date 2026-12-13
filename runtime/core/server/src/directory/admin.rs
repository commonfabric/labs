//! Decodes reserved administration records before entering the space writer.
//! Only the writer supplies labels, authority and history positions.

use super::{Peer, create::Live};
use crate::{
    lifecycle::now,
    plans::ReviewCrypto,
    protocol::{EventMessage, ReasonClass},
};
use commonfabric_core_abi::space::{decode_evidence, read_arguments};
use commonfabric_core_exec::space_instance::{AdminError, PrincipalId, Replay};
use commonfabric_core_ir::{
    identity::Id,
    plan::{InputId, LineageId},
};
use commonfabric_core_store::{
    instances::{Binding, Labeled, Source},
    log::{EventOutcome, LoggedArgument, RefusalReason},
    schema::Value,
    sequencer::{EventOverlay, QueuedEvent},
};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, AdminError>;
fn invalid() -> AdminError {
    ReasonClass::Invalid.into()
}

fn bytes(v: &Value) -> Result<&[u8]> {
    let Value::Bytes(bytes) = v else {
        return Err(invalid());
    };
    Ok(bytes)
}

fn fixed<const N: usize>(v: &Value) -> Result<[u8; N]> {
    bytes(v)?.try_into().map_err(|_| invalid())
}

fn binding(v: &Value) -> Result<Binding> {
    match v {
        Value::Bool(_)
        | Value::Int(_)
        | Value::Text(_)
        | Value::Bytes(_)
        | Value::Enum(_)
        | Value::Number(_)
        | Value::Unit => Ok(Binding {
            source: Source::Value(Labeled {
                value: v.clone(),
                label: 0,
            }),
            fields: BTreeMap::new(),
            allow_skip: false,
        }),
        _ => Err(invalid()),
    }
}

impl Live {
    pub(super) fn admin(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
        pool: &crate::compile::CompilePool,
    ) -> Result<Value> {
        let session = peer.session;
        let actor = session.principal;
        let args = read_arguments(&m.arguments).ok_or_else(invalid)?;
        let arg = |id| args.get(&id).ok_or_else(invalid);
        let first = arg(1)?;
        let n = || Ok::<_, AdminError>(u64::from_le_bytes(fixed(first)?));
        let time = now() as i64;
        if let Some(id) = branch {
            let view = self.branch(peer, id).ok_or(ReasonClass::NotFound)?;
            // Rehearse removal as a private instance tombstone. Only merge
            // can re-admit that input to the main instance journal.
            if m.handler != 11 || args.len() != 1 || m.evidence.is_some() {
                return Err(ReasonClass::Policy.into());
            }
            let instance = Id::from_bytes(fixed(first)?);
            let mut image = super::branch::Image::load(self, view)?;
            if image.removed.contains(instance.as_bytes()) {
                return Err(ReasonClass::NotFound.into());
            }
            if !self
                .core
                .instances(actor)?
                .iter()
                .any(|v| v.instance_id == instance && v.created_at_position <= view.base_batch)
            {
                return Err(ReasonClass::NotFound.into());
            }
            let event = QueuedEvent {
                ingress: view.event_count as u64 + 1,
                principal: actor.0,
                target: b"cf-space/remove".to_vec(),
                retry_key: None,
                plan_hash: super::views::plan().0,
                arguments: vec![LoggedArgument {
                    value: instance.as_bytes().to_vec(),
                    label: 0,
                }],
                evidence: None,
                admitted_at_ms: time,
                random_seed: [0; 32],
            };
            self.core.branch_event(
                session,
                id,
                event,
                EventOverlay::new(EventOutcome::Accepted(vec![])),
            )?;
            image.remove(*instance.as_bytes());
            image.save(self, id)?;
            return Ok(Value::Unit);
        }
        if matches!(m.handler, 10 | 11)
            && self.core.role(actor).is_some_and(|r| r.is_owner())
            && !peer.access(self).is_some_and(|r| r.is_owner())
            && !self.core.instances(actor)?.iter().any(|v| {
                v.created_by == actor
                    && v.instance_id.as_bytes().as_slice() == bytes(first).unwrap_or_default()
            })
        {
            return Err(ReasonClass::Policy.into());
        }
        match (m.handler, args.len()) {
            (6, 1) => {
                let proof = m.evidence.as_deref().and_then(decode_evidence);
                self.core
                    .recover(&ReviewCrypto, session, n()?, proof.as_ref(), time)?;
            }
            (9, 3) => {
                let Value::Record(inputs) = arg(2)? else {
                    return Err(invalid());
                };
                let Value::Bool(root) = arg(3)? else {
                    return Err(invalid());
                };
                if *root && !peer.access(self).is_some_and(|r| r.is_owner()) {
                    return Err(ReasonClass::Policy.into());
                }
                let bindings = inputs
                    .iter()
                    .map(|(id, v)| Ok((InputId(*id), binding(v)?)))
                    .collect::<Result<_>>()?;
                let instance = self.core.instantiate_event(
                    session,
                    LineageId(fixed(first)?),
                    &bindings,
                    *root,
                    time,
                    Some((&m.client_event_id, self.position + 1)),
                )?;
                return Ok(Value::Bytes(instance.instance_id.as_bytes().to_vec()));
            }
            (10, 3) => {
                let Value::Int(input) = arg(2)? else {
                    return Err(invalid());
                };
                self.core.bind(
                    session,
                    Id::from_bytes(fixed(first)?),
                    InputId((*input).try_into().map_err(|_| invalid())?),
                    &binding(arg(3)?)?,
                    time,
                )?;
            }
            (11, 1) => self
                .core
                .remove(session, Id::from_bytes(fixed(first)?), time)?,
            (12, 1) => self.core.forget(session, LineageId(fixed(first)?), time)?,
            (13, 1) => {
                let image = super::branch::Image::fork(self, actor)?;
                let id = self.core.branch(session, n()?)?;
                image.save(self, id)?;
                return Ok(Value::Bytes(id.to_le_bytes().to_vec()));
            }
            (14, 1) => {
                let id = n()?;
                let view = self.branch(peer, id).ok_or(ReasonClass::NotFound)?;
                super::branch::Image::load(self, view)?;
                let mut live = self
                    .core
                    .instances(actor)?
                    .into_iter()
                    .map(|v| v.instance_id)
                    .collect::<std::collections::BTreeSet<_>>();
                let mut removals = vec![];
                let mut previous = self.previous_locks(actor)?;
                let mut result =
                    self.core
                        .merge_branch(session, id, time, |input| match input {
                            Replay::Save(save) => {
                                super::source::replay(save, pool, peer, &mut previous)
                            }
                            Replay::Event(_, e)
                                if e.target == b"cf-space/remove" && e.principal == actor.0 =>
                            {
                                let [arg] = e.arguments.as_slice() else {
                                    return Err(invalid());
                                };
                                let instance = Id::from_bytes(
                                    arg.value.as_slice().try_into().map_err(|_| invalid())?,
                                );
                                if !live.remove(&instance) {
                                    return Err(ReasonClass::NotFound.into());
                                }
                                removals.push((e.ingress, instance));
                                Ok(EventOutcome::Accepted(vec![]))
                            }
                            Replay::Event(store, e) => {
                                if !e
                                    .target
                                    .first_chunk::<32>()
                                    .is_some_and(|v| live.contains(&Id::from_bytes(*v)))
                                {
                                    return Err(ReasonClass::NotFound.into());
                                }
                                self.application.replay(store, peer, e, id, self.generation)
                            }
                        })?;
                for (ingress, instance) in removals {
                    if let Err(error) = self.core.remove(session, instance, time) {
                        let AdminError::Refused(class) = error else {
                            return Err(error);
                        };
                        if let Some((_, outcome)) =
                            result.outcomes.iter_mut().find(|(n, _)| *n == ingress)
                        {
                            *outcome = EventOutcome::Refused(RefusalReason::class(class));
                        }
                    }
                }
                return Ok(Value::Array(
                    result
                        .outcomes
                        .into_iter()
                        .map(|(ingress, outcome)| Some(merge_outcome(ingress, outcome)))
                        .collect(),
                ));
            }
            (15, 1) => self.core.discard_branch(session, n()?)?,
            (16, 1 | 2) => {
                let sender = if args.len() == 2 {
                    PrincipalId(fixed(arg(2)?)?)
                } else {
                    actor
                };
                if sender != actor && !peer.access(self).is_some_and(|r| r.is_owner()) {
                    return Err(ReasonClass::Policy.into());
                }
                self.core.undo(session, sender, bytes(first)?, time)?;
            }
            _ => return Err(invalid()),
        }
        Ok(Value::Unit)
    }
}

/// Releases the ordered verdict and public reason without exposing a
/// handler result or the private commit bit of an undisclosed invocation.
fn merge_outcome(ingress: u64, outcome: EventOutcome) -> Value {
    use crate::protocol::Disposition;
    let disposition = match outcome {
        EventOutcome::Accepted(_) => None,
        EventOutcome::Refused(reason) => Some(reason.disposition()),
        EventOutcome::Invocation { receipt, .. } => Some(receipt.disposition),
    };
    let (status, reason) = match disposition {
        None | Some(Disposition::Committed { .. }) => ("committed", None),
        Some(Disposition::Refused { reason }) => ("refused", Some(reason.class())),
        Some(Disposition::Fault) => ("refused", Some(ReasonClass::Handler)),
        Some(Disposition::PlanChanged) => ("refused", Some(ReasonClass::Guard)),
        Some(Disposition::Undisclosed) => ("undisclosed", None),
    };
    let mut fields = BTreeMap::from([
        (1, Value::Bytes(ingress.to_le_bytes().to_vec())),
        (2, Value::text(&status.into())),
    ]);
    if let Some(class) = reason {
        fields.insert(3, Value::Enum(class as u32));
    }
    Value::Record(fields)
}

/// Describes the ordered outcomes returned by the reserved merge verb.
pub(super) fn merge_result() -> commonfabric_core_abi::describe::Type {
    use commonfabric_core_abi::describe::{Field, Type};
    let fields = [
        (1, "ingress", "bytes"),
        (2, "status", "text"),
        (3, "reason", "enum"),
    ]
    .into_iter()
    .map(|(id, name, ty)| Field {
        id,
        name: name.into(),
        optional: id == 3,
        label: "public".into(),
        ty: Type::Scalar(ty.into()),
    })
    .collect();
    Type::Array(Box::new(Type::Record(fields)))
}
