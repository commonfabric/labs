//! The space writer records decisions in the same batch as their changes.
//! Retry and outcome queries read those decisions without replaying a verb.

use super::{Peer, create::Live};
use crate::{
    HostResult,
    exec_core::Retry,
    lifecycle::now,
    plans::ReviewCrypto,
    protocol::{EventMessage, Outcome, ReasonClass, SettledState, call},
    queue::rejected,
};
use commonfabric_core_abi::space::{decode_evidence, read_arguments, space_verb};
use commonfabric_core_address::{Address, Entity};
use commonfabric_core_exec::space_instance::{
    AdminError, Call, Presentation, PrincipalId, SPACE_VERBS, SpaceVerbId,
};
use commonfabric_core_ir::{bundle::content_hash, identity::Id};
use commonfabric_core_store::{events::EventTarget, log::EventOutcome, schema::Value};

impl Live {
    fn target(&self, handler: u32) -> EventTarget {
        EventTarget {
            instance: self.instance,
            handler,
            owning_row: None,
        }
    }

    pub(super) fn lookup(&mut self, key: Retry) -> HostResult<SettledState> {
        for (_, verb) in SPACE_VERBS {
            let target = self.target(verb as u32);
            if content_hash(&target.encode()) == key.target
                && let Some(receipt) = self.core.store().space_receipt(
                    PrincipalId(key.principal),
                    target,
                    &key.event,
                )?
            {
                return Ok(SettledState::Found(receipt));
            }
        }
        self.application.receipts.query(key)
    }

    fn branch_receipt(
        &self,
        actor: PrincipalId,
        id: u64,
        m: &EventMessage,
    ) -> Result<Option<call::Outcome>, AdminError> {
        let (_, events) = self.core.branch_image(actor, id)?;
        Ok(events.into_iter().find_map(|e| {
            if e.target == b"cf-space/remove"
                && e.principal == actor.0
                && let EventOutcome::Invocation { receipt, .. } = e.outcome
                && receipt.event.as_ref() == Some(&m.client_event_id)
            {
                Some(*receipt)
            } else {
                None
            }
        }))
    }

    pub(super) fn settle(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
        pool: &crate::compile::CompilePool,
        verb: SpaceVerbId,
        presented: Option<Presentation>,
    ) -> HostResult<Outcome> {
        if m.plan.is_some_and(|hash| hash != super::views::plan().0)
            || m.owning_row.is_some()
            || !m.dependencies.is_empty()
            || m.client_event_id.len() < 16
            || !matches!(m.session_values.as_slice(), [] | [0, 0, 0, 0])
        {
            return Ok(rejected(ReasonClass::Invalid));
        }
        let actor = peer.session.principal;
        if let Some(id) = branch {
            if verb != SpaceVerbId::Remove || self.branch(peer, id).is_none() {
                return Ok(rejected(ReasonClass::NotFound));
            }
            if let Some(r) = self
                .branch_receipt(actor, id, m)
                .map_err(|_| "Cannot read branch receipt")?
            {
                return Ok(Outcome::Receipt(Box::new(r)));
            }
        } else if verb != SpaceVerbId::Redeem
            && let Some(r) = self.core.store().space_receipt(
                actor,
                self.target(m.handler),
                &m.client_event_id,
            )?
        {
            return Ok(Outcome::Receipt(Box::new(r)));
        }
        self.core.set_call(Some(Call {
            instance: self.instance,
            key: m.client_event_id.clone(),
            digest: presented.map_or_else(|| content_hash(&m.arguments), Presentation::digest),
            created: m.created_at_ms as i64,
            provenance: peer.provenance(),
        }));
        let result = self.execute_space(peer, m, branch, pool, presented);
        self.core.set_call(None);
        let receipt = match result {
            Ok(r) => r,
            Err(
                AdminError::Store(e)
                | AdminError::History(commonfabric_core_store::history::Error::Store(e)),
            ) => return Err(e.into()),
            Err(e) => {
                let class = match e {
                    AdminError::Refused(c) => c,
                    AdminError::Save(r) => r.class(),
                    _ => ReasonClass::Guard,
                };
                if branch.is_some() || matches!(class, ReasonClass::Invalid | ReasonClass::NotFound)
                {
                    return Ok(rejected(class));
                }
                self.core.set_call(Some(Call {
                    instance: self.instance,
                    key: m.client_event_id.clone(),
                    digest: presented
                        .map_or_else(|| content_hash(&m.arguments), Presentation::digest),
                    created: m.created_at_ms as i64,
                    provenance: peer.provenance(),
                }));
                let refusal = self.core.refuse(actor, verb, class, now() as i64);
                self.core.set_call(None);
                refusal?
            }
        };
        self.position = self
            .core
            .store()
            .reader()?
            .read(|s| Ok(s.image_positions()?.space_position + 1))?;
        Ok(Outcome::Receipt(Box::new(receipt)))
    }

    fn execute_space(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
        pool: &crate::compile::CompilePool,
        presented: Option<Presentation>,
    ) -> Result<call::Outcome, AdminError> {
        let session = peer.session;
        let actor = session.principal;
        let time = now() as i64;
        let invalid = ReasonClass::Invalid;
        let key = &m.client_event_id;
        match m.handler {
            8 => Ok(self.core.redeem_digest(
                session,
                key,
                m.arguments.as_slice().try_into().map_err(|_| invalid)?,
                presented,
                content_hash(&m.arguments),
                time,
            )?),
            1..=5 | 7 => {
                let evidence = m.evidence.as_deref().and_then(decode_evidence);
                let verb = space_verb(m.handler, &m.arguments).ok_or(invalid)?;
                Ok(self
                    .core
                    .invoke(&ReviewCrypto, session, key, verb, evidence.as_ref(), time)?)
            }
            17 | 18 => {
                let args = read_arguments(&m.arguments).ok_or(invalid)?;
                let name = match args.get(&1) {
                    Some(Value::Bytes(b)) => String::from_utf8(b.clone()).map_err(|_| invalid)?,
                    Some(Value::Text(b)) => std::str::from_utf8(b).map_err(|_| invalid)?.to_owned(),
                    _ => return Err(invalid.into()),
                };
                let address = |entity| {
                    Address::new(
                        peer.authority.clone(),
                        Some(crate::auth::did(&self.core.space_id())),
                        Some(entity),
                        vec![],
                    )
                    .map_err(|_| invalid)
                };
                address(Entity::Name(name.clone()))?;
                let role = peer.access(self).ok_or(ReasonClass::NotFound)?;
                let target = if m.handler == 17 {
                    let Some(Value::Bytes(b)) = args.get(&2) else {
                        return Err(invalid.into());
                    };
                    let id = b.as_slice().try_into().map_err(|_| invalid)?;
                    if !matches!(
                        self.resolve(role, &address(Entity::Row(id))?, peer, None),
                        Some(commonfabric_core_abi::resolve::Resolved::Found { .. })
                    ) {
                        return Err(ReasonClass::NotFound.into());
                    }
                    Some(Id::from_bytes(id))
                } else {
                    None
                };
                if args.len() != 1 + usize::from(target.is_some()) {
                    return Err(invalid.into());
                }
                Ok(self.core.change_name(actor, role, &name, target, time)?)
            }
            _ => {
                self.admin(peer, m, branch, pool)?;
                match branch {
                    Some(id) => self.branch_receipt(actor, id, m)?,
                    None => self
                        .core
                        .store()
                        .space_receipt(actor, self.target(m.handler), key)?,
                }
                .ok_or_else(|| {
                    commonfabric_core_store::binding::Error::Format(
                        "Missing administration receipt",
                    )
                    .into()
                })
            }
        }
    }
}
