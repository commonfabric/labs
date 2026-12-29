//! The space writer records decisions in the same batch as their changes.
//! Retry and outcome queries read those decisions without replaying a verb.

use super::{
    Peer,
    create::{Live, Turn},
    routing::Admission,
};
use crate::{
    HostResult,
    exec_core::{Receipts, Retry},
    lifecycle::now,
    plans::ReviewCrypto,
    protocol::{EventMessage, Outcome, ReasonClass, SettledState, call},
    queue::rejected,
};
use commonfabric_core_abi::space::{decode_evidence, read_arguments, space_verb};
use commonfabric_core_address::{Address, Entity};
use commonfabric_core_exec::space_instance::{
    AdminError, Call, Installation, Presentation, PrincipalId, SPACE_VERBS, SpaceVerbId, Subject,
    branch_installation_receipt, branch_invocation, branch_save,
};
use commonfabric_core_ir::{bundle::content_hash, identity::Id};
use commonfabric_core_store::{
    binding::{self, Snapshot},
    events::EventTarget,
    history::{self, Branch},
    log::EventOutcome,
    schema::Value,
};

pub(super) enum BranchOutcome {
    Install(Installation),
    Removal(u64, call::Outcome),
    Application {
        id: u64,
        instance: Id,
        valid: std::ops::RangeInclusive<u64>,
        receipt: Box<call::Outcome>,
    },
    NotFound(i64),
    Denied,
}

enum JournalRead {
    Changed,
    Ordinary,
    Resolved(BranchOutcome),
}

impl super::Directory {
    pub(crate) async fn branch_recorded(
        &self,
        pool: &crate::http::LookupPool,
        peer: &std::sync::Arc<Peer>,
        branch: u64,
        event: &EventMessage,
    ) -> HostResult<bool> {
        let space = event.space.as_slice().try_into()?;
        if !peer.verified.covers(&space) {
            return Ok(false);
        }
        let target = EventTarget {
            instance: event.instance.as_slice().try_into()?,
            handler: event.handler,
            owning_row: event
                .owning_row
                .as_deref()
                .map(TryInto::try_into)
                .transpose()?,
        };
        self.recorded(
            pool,
            peer,
            space,
            Some(branch),
            Some(target),
            &event.client_event_id,
        )
        .await
    }

    /// A duplicate install has no sequence cost, even after the window moves.
    pub(crate) async fn save_recorded(
        &self,
        pool: &crate::http::LookupPool,
        peer: &std::sync::Arc<Peer>,
        branch: Option<u64>,
        space: [u8; 32],
        event: &[u8],
    ) -> HostResult<bool> {
        if !peer.verified.covers(&space)
            || peer.verified.bounded()
            || !peer.verified.permits(super::views::LINEAGE.0, "save")
        {
            return Ok(false);
        }
        self.recorded(pool, peer, space, branch, None, event).await
    }

    async fn recorded(
        &self,
        pool: &crate::http::LookupPool,
        peer: &std::sync::Arc<Peer>,
        space: super::SpaceId,
        branch: Option<u64>,
        target: Option<EventTarget>,
        event: &[u8],
    ) -> HostResult<bool> {
        let turn = self.receipt_turn(pool, space).await?;
        let Some(live) = turn.slot.live.as_ref() else {
            return Ok(false);
        };
        let actor = peer.session.principal;
        let Some(id) = branch else {
            return Ok(matches!(
                live.core.saved_receipt(actor, event),
                Ok(Some(_)) | Err(AdminError::Save(_))
            ));
        };
        if !live.can_read_branch_receipt(peer, id) {
            return Ok(false);
        }
        let remove = live.target(SpaceVerbId::Remove as u32);
        let event = event.to_vec();
        self.read_receipts(pool, turn, false, move |s, _| {
            let Some(events) = Branch::receipt_events(s, actor, id)? else {
                return Ok(false);
            };
            Ok(match target {
                None => branch_save(&events, actor, &event).is_some(),
                Some(target) => {
                    let target = if target == remove {
                        b"cf-space/remove".to_vec()
                    } else {
                        target.encode()
                    };
                    branch_invocation(&events, actor, &target, &event).is_some()
                }
            })
        })
        .await
        .map(|(recorded, _)| recorded)
    }

    async fn receipt_turn(
        &self,
        pool: &crate::http::LookupPool,
        space: super::SpaceId,
    ) -> HostResult<Turn> {
        let turn = self.shared.turn(space).await?;
        self.woken(pool, turn).await
    }

    /// `turn` with its space open, unless the space cannot open now.
    async fn woken(&self, pool: &crate::http::LookupPool, mut turn: Turn) -> HostResult<Turn> {
        let space = turn.id;
        if turn.slot.live.is_none() && !turn.slot.fenced() {
            let shared = self.shared.clone();
            turn = pool
                .lookup(move || match turn.slot.wake(&shared, space) {
                    Err(error)
                        if !turn.slot.fenced() && !super::routing::retryable_wake(&*error) =>
                    {
                        Err(error)
                    }
                    _ => Ok(turn),
                })
                .await??;
        }
        Ok(turn)
    }

    async fn read_receipts<T: Send + 'static>(
        &self,
        pool: &crate::http::LookupPool,
        turn: Turn,
        keep_turn: bool,
        read: impl FnOnce(&Snapshot<'_>, &mut Receipts) -> HostResult<T> + Send + 'static,
    ) -> HostResult<(T, Option<Turn>)> {
        let space = turn.id;
        let generation = turn
            .slot
            .live
            .as_ref()
            .ok_or("Missing branch space")?
            .generation;
        // The reader can wait through maintenance without holding the writer.
        // Keep the space resident until the worker releases the lane, even
        // if the requesting socket disconnects while the work is queued.
        let lease = self.shared.lease(space);
        let held = keep_turn.then_some(turn);
        let readers = self.shared.readers(space).ok_or("Missing branch reader")?;
        let result = pool
            .lookup(move || {
                let _lease = lease;
                let mut readers = readers.lock().unwrap();
                let lane = readers
                    .as_mut()
                    .filter(|r| r.generation == generation)
                    .ok_or("Branch reader changed")?;
                lane.reader.read(|s| Ok(read(s, &mut lane.receipts)))?
            })
            .await??;
        Ok((result, held))
    }

    /// Matches private journal targets before dispatch. Delivery checks the
    /// current session, membership and branch admission under the next turn.
    pub(crate) async fn outcome_turn(
        &self,
        pool: &crate::http::LookupPool,
        peer: &Peer,
        query: &commonfabric_core_abi::outcome_query::OutcomeQuery,
        admission: &mut Admission,
        permit: Option<crate::interconnect::WritePermit>,
    ) -> HostResult<Turn> {
        use commonfabric_core_protocol::outcome_query::{branch_target, installation_branch};
        let space = query.space_id;
        let turn = self.shared.turn_holding(space, permit).await;
        if !peer.verified.covers(&space) {
            return Ok(turn);
        }
        let mut turn = self.woken(pool, turn).await?;
        // A busy writer can invalidate every off-turn snapshot. Keep the
        // turn for a single retry using the same reader and receipt index.
        let mut on_turn = false;
        loop {
            let Some(live) = turn.slot.live.as_ref().filter(|l| peer.access(l).is_some()) else {
                return Ok(turn);
            };
            let actor = peer.session.principal;
            let target = query.target;
            let event = query.client_event_id;
            let install = installation_branch(target);
            if install == Some(None)
                || target == content_hash(b"cf-save-v2\0")
                || live.space_handler(target).is_some()
            {
                return Ok(turn);
            }
            let generation = live.generation;
            let unchanged = live.core.store().unchanged();
            let (result, held) = if let Some(Some(id)) = install {
                if !peer.verified.permits(super::views::LINEAGE.0, "save")
                    || peer.verified.bounded()
                    || !live.can_read_branch_receipt(peer, id)
                {
                    admission.branch_outcome = Some(Box::new(BranchOutcome::Denied));
                    return Ok(turn);
                }
                self.read_receipts(pool, turn, on_turn, move |s, _| {
                    let Some(events) = Branch::receipt_events(s, actor, id)? else {
                        return Ok(JournalRead::Changed);
                    };
                    let receipt = match branch_installation_receipt(&events, actor, &event) {
                        // This build does not decode the plan that was saved.
                        Err(binding::Error::Plan(_)) => BranchOutcome::Denied,
                        receipt => {
                            receipt?.map_or(BranchOutcome::NotFound(0), BranchOutcome::Install)
                        }
                    };
                    Ok(JournalRead::Resolved(receipt))
                })
                .await?
            } else {
                // A branch target hashes the entire invocation site and branch ID.
                // An unknown digest can also be an ordinary application retry.
                let owner = if live.admits_branch_receipts(peer) {
                    actor
                } else {
                    live.journal_owner()?
                };
                let ids: Vec<_> = live
                    .core
                    .branch_ids(owner)
                    .map_err(|_| "Cannot list branches")?
                    .collect();
                let remove =
                    EventMessage::target_for(live.instance, SpaceVerbId::Remove as u32, None);
                let authority = peer.verified.clone();
                let key = Retry {
                    principal: actor.0,
                    target,
                    event,
                };
                let path = live.core.store().path().to_owned();
                self.read_receipts(pool, turn, on_turn, move |s, receipts| {
                    let Some(trimmed_before_ms) = receipts.missing_before(s, key)? else {
                        return Ok(JournalRead::Ordinary);
                    };
                    for id in ids {
                        let Some(events) = Branch::receipt_events(s, owner, id)? else {
                            return Ok(JournalRead::Changed);
                        };
                        if branch_target(remove, id) == target {
                            let Some(mut receipt) =
                                branch_invocation(&events, actor, b"cf-space/remove", &event)
                                    .cloned()
                            else {
                                return Ok(JournalRead::Resolved(BranchOutcome::NotFound(
                                    trimmed_before_ms,
                                )));
                            };
                            authority.bind_observation(&mut receipt, Default::default());
                            return Ok(JournalRead::Resolved(BranchOutcome::Removal(id, receipt)));
                        }
                        for entry in events {
                            let entry = entry.logged;
                            if entry.principal == actor.0
                                && let EventOutcome::Invocation { mut receipt, .. } = entry.outcome
                                && receipt.event.as_deref() == Some(&event)
                                && matches!(entry.target.len(), 36 | 68)
                                && branch_target(content_hash(&entry.target), id) == target
                            {
                                let valid = receipts.deliver_snapshot(
                                    s,
                                    key,
                                    &authority,
                                    &entry.target,
                                    &mut receipt,
                                )?;
                                let instance =
                                    *entry.target.first_chunk().ok_or("Invalid event target")?;
                                return Ok(JournalRead::Resolved(BranchOutcome::Application {
                                    id,
                                    instance: Id::from_bytes(instance),
                                    valid,
                                    receipt,
                                }));
                            }
                        }
                    }
                    // Only a matching ordinary retry may return to writer retention.
                    if generation > 0
                        && let Some(path) = super::restore::location(&path)?
                        && super::restore::restored_receipt(&path, key)?.is_some()
                    {
                        return Ok(JournalRead::Ordinary);
                    }
                    Ok(JournalRead::Resolved(BranchOutcome::NotFound(
                        trimmed_before_ms,
                    )))
                })
                .await?
            };
            turn = match held {
                Some(turn) => turn,
                None => self.receipt_turn(pool, space).await?,
            };
            let Some(current) = turn
                .slot
                .live
                .as_ref()
                .filter(|l| l.generation == generation)
            else {
                admission.branch_outcome = Some(Box::new(BranchOutcome::Denied));
                return Ok(turn);
            };
            let outcome = match result {
                JournalRead::Changed => {
                    if on_turn || unchanged(current.core.store()) {
                        return Err("Branch journal disagrees with space metadata".into());
                    }
                    on_turn = true;
                    continue;
                }
                JournalRead::Ordinary => return Ok(turn),
                JournalRead::Resolved(outcome) => outcome,
            };
            if !on_turn
                && let BranchOutcome::Application { valid, .. } = &outcome
                && (!unchanged(current.core.store()) || !valid.contains(&(now() / 1000)))
            {
                on_turn = true;
                continue;
            }
            admission.branch_outcome = Some(Box::new(outcome));
            return Ok(turn);
        }
    }
}

impl Live {
    // Branch admission is shared by the owners. Each receipt lookup also
    // matches the session principal against the actor recorded on the event.
    fn admits_branch_receipts(&self, peer: &Peer) -> bool {
        peer.access(self).is_some_and(|role| role.is_owner())
            && peer.verified.owner_metadata()
            && peer.verified.live(now()).is_ok()
    }

    pub(super) fn can_read_branch_receipt(&self, peer: &Peer, id: u64) -> bool {
        self.admits_branch_receipts(peer)
            && self
                .core
                .branch_ids(peer.session.principal)
                .is_ok_and(|mut ids| ids.any(|branch| branch == id))
    }

    fn undisclosed(&self, key: Retry) -> SettledState {
        SettledState::Found(call::Outcome {
            not_kept: vec![],
            observation: None,
            event: Some(key.event.to_vec()),
            request: None,
            generation: self.generation,
            disposition: call::Disposition::Undisclosed,
        })
    }

    fn target(&self, handler: u32) -> EventTarget {
        EventTarget {
            instance: self.instance,
            handler,
            owning_row: None,
        }
    }

    // RULING-PENDING(IDENT-26) Recover the original creation label
    // for retries and outcome queries, independently of the new session.
    pub(super) fn space_observation(
        &self,
        peer: &Peer,
        handler: u32,
        receipt: &mut call::Outcome,
    ) -> HostResult<()> {
        if !peer
            .verified
            .admits_space(&commonfabric_core_exec::roles::SpaceRoles::new(
                self.core.store().members(),
            ))
        {
            receipt.disposition = call::Disposition::Undisclosed;
        }
        let mut label = commonfabric_core_kernel::Label::default();
        if super::requests::is_verb(handler) {
            // Every value of a request has a label of its own.
            match super::requests::observed(self, peer, &receipt.disposition)? {
                Some(observed) => label = observed,
                None => receipt.disposition = call::Disposition::Undisclosed,
            }
        } else if !peer
            .verified
            .admits_space(&commonfabric_core_exec::roles::SpaceRoles::new(
                self.core.store().members(),
            ))
        {
            receipt.disposition = call::Disposition::Undisclosed;
        }
        if handler == SpaceVerbId::Instantiate as u32
            && let call::Disposition::Committed {
                result: call::Shown::Value(Value::Bytes(bytes)),
                ..
            } = &receipt.disposition
        {
            let id = Id::from_bytes(bytes.as_slice().try_into()?);
            if let Some(class) = self.core.store().read(|s| s.instance_label(id))? {
                let classes = commonfabric_core_store::labels::LabelStore::open(self.core.store())?;
                let handle = classes.label(class).ok_or("Unknown existence class")?;
                let shape = classes.dictionary().resolve(handle)?;
                let person = peer.session.principal;
                let limit = peer.verified.limit_as(person);
                if !crate::describe::clearance(person, &classes, limit.as_ref()).allows(shape)
                    || !shape.exchange_units().is_empty()
                {
                    receipt.disposition = call::Disposition::Undisclosed;
                }
                label.confidentiality = shape.confidentiality().to_vec();
                label.integrity = shape.integrity().to_vec();
            }
        }
        peer.verified.bind_observation(receipt, label);
        Ok(())
    }

    /// Reads the position that the next change of the space follows.
    pub(crate) fn read_position(&mut self) -> HostResult<()> {
        let mut reader = self.core.store().reader()?;
        self.position = reader.read(|s| Ok(s.image_positions()?.space_position + 1))?;
        Ok(())
    }

    fn space_handler(&self, digest: [u8; 32]) -> Option<u32> {
        SPACE_VERBS
            .into_iter()
            .map(|(_, v)| v as u32)
            .chain(
                commonfabric_core_exec::space_instance::following::VERBS
                    .iter()
                    .map(|v| v.1 as u32),
            )
            .chain(
                commonfabric_core_exec::space_instance::requests::VERBS
                    .iter()
                    .map(|v| v.1 as u32),
            )
            .find(|&handler| content_hash(&self.target(handler).encode()) == digest)
    }

    pub(super) fn lookup(
        &mut self,
        key: Retry,
        peer: &Peer,
        branch: Option<BranchOutcome>,
    ) -> HostResult<SettledState> {
        let installation = match branch {
            Some(BranchOutcome::Denied) => return Ok(self.undisclosed(key)),
            Some(BranchOutcome::NotFound(trimmed_before_ms)) => {
                return Ok(self.not_recorded(trimmed_before_ms));
            }
            Some(BranchOutcome::Application {
                id,
                instance,
                valid,
                mut receipt,
            }) => {
                if !self.can_read_branch_receipt(peer, id)
                    || !self.core.live_instance(instance)
                    || !valid.contains(&(now() / 1000))
                {
                    return Ok(self.undisclosed(key));
                }
                receipt.generation = self.generation;
                return Ok(SettledState::Found(*receipt));
            }
            Some(BranchOutcome::Removal(id, mut receipt)) => {
                if !self.can_read_branch_receipt(peer, id) {
                    return Ok(self.undisclosed(key));
                }
                receipt.generation = self.generation;
                return Ok(SettledState::Found(receipt));
            }
            Some(BranchOutcome::Install(receipt)) => Some(receipt),
            None => None,
        };
        let install = commonfabric_core_protocol::outcome_query::installation_branch(key.target);
        if (install.is_some() || key.target == content_hash(b"cf-save-v2\0"))
            && !peer.verified.bounded()
            && peer.verified.permits(super::views::LINEAGE.0, "save")
        {
            let actor = peer.session.principal;
            let receipt = if let Some(Some(id)) = install {
                if !self.can_read_branch_receipt(peer, id) {
                    return Ok(self.undisclosed(key));
                }
                Ok(installation)
            } else {
                self.core
                    .saved_receipt(actor, &key.event)
                    .and_then(|receipt| {
                        receipt
                            .map(|saved| {
                                let (lock, imports) = if install.is_some() {
                                    self.core.save_files(actor, saved)?
                                } else {
                                    Default::default()
                                };
                                Ok(Installation {
                                    saved,
                                    lock,
                                    imports,
                                })
                            })
                            .transpose()
                    })
            };
            let disposition = match receipt {
                Ok(Some(Installation {
                    saved,
                    lock,
                    imports,
                })) => {
                    let bytes = if install.is_some() {
                        self.installation_reply(key.event, saved, lock, imports)?
                    } else {
                        saved.plan_hash.0.to_vec()
                    };
                    Some(call::Disposition::Committed {
                        positions: call::Positions {
                            space: saved.position,
                            user: None,
                        },
                        result: call::Shown::Value(call::Value::Bytes(bytes)),
                        minted: vec![],
                    })
                }
                Err(AdminError::Save(reason)) => Some(call::Disposition::Refused {
                    reason: call::Reason::new(reason.class()),
                }),
                Ok(None) => None,
                Err(AdminError::Refused(_)) => Some(call::Disposition::Undisclosed),
                Err(_) => return Err("Cannot read installation receipt".into()),
            };
            if let Some(disposition) = disposition {
                let mut receipt = call::Outcome {
                    not_kept: vec![],
                    observation: None,
                    event: Some(key.event.to_vec()),
                    request: None,
                    generation: self.generation,
                    disposition,
                };
                peer.verified
                    .bind_observation(&mut receipt, Default::default());
                return Ok(SettledState::Found(receipt));
            }
        }
        if let Some(handler) = self.space_handler(key.target)
            && let Some(receipt) = self.core.store().space_receipt(
                PrincipalId(key.principal),
                self.target(handler),
                &key.event,
            )?
        {
            let mut receipt = receipt;
            receipt.generation = self.generation;
            if !peer.verified.owner_metadata() {
                receipt.disposition = call::Disposition::Undisclosed;
            }
            self.space_observation(peer, handler, &mut receipt)?;
            return Ok(SettledState::Found(receipt));
        }
        let mut state =
            self.application
                .receipts
                .query_in(self.core.store(), key, &peer.verified)?;
        if let SettledState::Found(r) = &mut state {
            r.generation = self.generation;
        }
        let SettledState::NotRecorded { trimmed_before_ms } = state else {
            return Ok(state);
        };
        if let Some(path) = super::restore::location(self.core.store().path())? {
            if self.generation > 0
                && let Some((target, mut receipt)) = super::restore::restored_receipt(&path, key)?
            {
                let instance = *target.first_chunk::<32>().ok_or("Invalid journal target")?;
                receipt.generation = self.generation;
                receipt.event = Some(key.event.to_vec());
                if instance == self.instance {
                    let handler = u32::from_le_bytes(target[32..].try_into()?);
                    if !peer.verified.owner_metadata() {
                        receipt.disposition = call::Disposition::Undisclosed;
                    }
                    self.space_observation(peer, handler, &mut receipt)?;
                } else {
                    if target
                        == (EventTarget {
                            instance,
                            handler: commonfabric_core_abi::collaborative::EDIT,
                            owning_row: None,
                        })
                        .encode()
                    {
                        crate::exec_core::hide_version(&mut receipt);
                    }
                    self.application.receipts.deliver_in(
                        self.core.store(),
                        &peer.verified,
                        instance,
                        &mut receipt,
                        None,
                    )?;
                }
                return Ok(SettledState::Found(receipt));
            }
            return Ok(self.not_recorded(trimmed_before_ms));
        }
        Ok(state)
    }

    fn not_recorded(&self, trimmed_before_ms: i64) -> SettledState {
        let gap = self.journal_gap_gen;
        if gap != 0 || self.generation > 0 {
            SettledState::NotRecordedWithRestore {
                trimmed_before_ms,
                restore: commonfabric_core_protocol::outcome_query::RestoreGeneration {
                    generation: self.generation,
                    journal_gap_gen: (gap != 0).then_some(gap),
                },
            }
        } else {
            SettledState::NotRecorded { trimmed_before_ms }
        }
    }

    // The host needs a current owner to read the private journal when
    // the sender has lost branch admission (CALL-21).
    fn journal_owner(&self) -> HostResult<PrincipalId> {
        self.core
            .store()
            .members()
            .snapshot()
            .ok_or("Cannot read members")?
            .into_iter()
            .find_map(|entry| match entry.member.subject {
                Subject::Principal(id) if entry.member.role.is_owner() => Some(id),
                _ => None,
            })
            .ok_or_else(|| "Missing space owner".into())
    }

    fn branch_receipt(
        &self,
        actor: PrincipalId,
        id: u64,
        event: &[u8],
    ) -> Result<Option<call::Outcome>, AdminError> {
        self.removal_receipt(actor, actor, id, event)
    }

    fn removal_receipt(
        &self,
        owner: PrincipalId,
        actor: PrincipalId,
        id: u64,
        event: &[u8],
    ) -> Result<Option<call::Outcome>, AdminError> {
        let (_, events) = self.core.branch_image(owner, id)?;
        Ok(branch_invocation(&events, actor, b"cf-space/remove", event).cloned())
    }

    pub(super) fn settle(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
        compiled: &super::source::Compilations,
        verb: SpaceVerbId,
        presented: Option<Presentation>,
    ) -> HostResult<(Outcome, Option<bool>)> {
        if m.plan.is_some_and(|hash| hash != super::views::plan().0)
            || m.owning_row.is_some()
            || !m.dependencies.is_empty()
            || m.client_event_id.len() < 16
            || !matches!(m.session_values.as_slice(), [] | [0, 0, 0, 0])
        {
            return Ok((rejected(ReasonClass::Invalid), None));
        }
        let actor = peer.session.principal;
        if let Some(id) = branch {
            if verb != SpaceVerbId::Remove || self.branch(peer, id).is_none() {
                return Ok((rejected(ReasonClass::NotFound), None));
            }
            if let Some(r) = self
                .branch_receipt(actor, id, &m.client_event_id)
                .map_err(|_| "Cannot read branch receipt")?
            {
                return Ok((Outcome::Receipt(Box::new(r)), None));
            }
        } else if verb != SpaceVerbId::Redeem
            && let Some(r) = self.core.store().space_receipt(
                actor,
                self.target(m.handler),
                &m.client_event_id,
            )?
        {
            return Ok((Outcome::Receipt(Box::new(r)), None));
        }
        let guarded = branch.is_none() && matches!(m.handler, 1..=8 | 19 | 20);
        let previous = guarded
            .then(|| {
                super::restore::Journal::begin(&mut self.application.journal, self.core.store())
            })
            .transpose()?;
        self.core.set_authenticated_call(
            Call {
                instance: self.instance,
                key: m.client_event_id.clone(),
                digest: presented.map_or_else(|| content_hash(&m.arguments), Presentation::digest),
                created: m.created_at_ms as i64,
                provenance: peer.provenance(),
            },
            peer.verified.invocation_proof(m),
        );
        let result = self.execute_space(peer, m, branch, compiled, presented);
        self.core.set_call(None);
        let receipt = match result {
            Ok(r) => r,
            Err(AdminError::Store(e) | AdminError::History(history::Error::Store(e)))
                if !matches!(e, binding::Error::WalBudgetExceeded) =>
            {
                return Err(e.into());
            }
            Err(e) => {
                let class = match e {
                    // Nothing of the commit remains (STORE-83).
                    AdminError::Store(_) | AdminError::History(history::Error::Store(_)) => {
                        ReasonClass::Budget
                    }
                    AdminError::Refused(c) => c,
                    AdminError::Save(r) => r.class(),
                    AdminError::History(
                        history::Error::Undecoded(_) | history::Error::AmbiguousPlan(_),
                    ) => ReasonClass::Unavailable,
                    _ => ReasonClass::Guard,
                };
                // Nothing is recorded for a provider that cannot be read, so
                // the client can send the same event again.
                if class == ReasonClass::Unavailable
                    && !self.application.busy_sources.borrow().is_empty()
                {
                    return Ok((self.before_admission(peer, class), previous));
                }
                // A client sends a delegation again if it lost the answer, so
                // the refusal of one that is already here needs no record.
                let repeated = verb == SpaceVerbId::RecordDelegation && class == ReasonClass::Guard;
                if branch.is_some()
                    || repeated
                    || matches!(class, ReasonClass::Invalid | ReasonClass::NotFound)
                {
                    return Ok((rejected(class), previous));
                }
                let recorded = self.core.store().space_receipt(
                    actor,
                    self.target(m.handler),
                    &m.client_event_id,
                )?;
                if let Some(receipt) = recorded {
                    receipt
                } else {
                    self.core.set_authenticated_call(
                        Call {
                            instance: self.instance,
                            key: m.client_event_id.clone(),
                            digest: presented
                                .map_or_else(|| content_hash(&m.arguments), Presentation::digest),
                            created: m.created_at_ms as i64,
                            provenance: peer.provenance(),
                        },
                        peer.verified.invocation_proof(m),
                    );
                    let refusal = self.core.refuse(actor, verb, class, now() as i64);
                    self.core.set_call(None);
                    refusal?
                }
            }
        };
        let positions = self.core.store().reader()?.read(|s| s.image_positions())?;
        if guarded && matches!(receipt.disposition, call::Disposition::Committed { .. }) {
            if verb == SpaceVerbId::Leave {
                super::restore::Journal::append(
                    &mut self.application.journal,
                    self.core.store(),
                    positions.batch,
                )?;
            } else {
                super::restore::capture(self.core.store(), self.instance)?;
            }
        }
        self.position = positions.space_position + 1;
        Ok((Outcome::Receipt(Box::new(receipt)), previous))
    }

    fn execute_space(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
        compiled: &super::source::Compilations,
        presented: Option<Presentation>,
    ) -> Result<call::Outcome, AdminError> {
        let session = peer.session;
        let actor = session.principal;
        let time = now() as i64;
        peer.verified
            .live(time as u64)
            .map_err(|_| ReasonClass::ENDED)?;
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
                if evidence.is_none()
                    && m.evidence.as_deref().is_some_and(|b| {
                        commonfabric_core_protocol::interaction::Signed::decode(b).is_ok()
                    })
                {
                    let proof = self.signed_space(peer, m, verb.id(), verb.args_digest(), time)?;
                    return Ok(self.core.invoke(
                        &proof,
                        session,
                        key,
                        verb,
                        Some(&proof.evidence()),
                        time,
                    )?);
                }
                // A `delete` with no evidence comes only from a session of the
                // principal's own key (SPACE-26).
                if verb.id() == SpaceVerbId::Delete
                    && evidence.is_none()
                    && (m.evidence.is_some() || !peer.direct())
                {
                    return Err(ReasonClass::Evidence.into());
                }
                let writer = if verb.id() == SpaceVerbId::Leave {
                    self.application
                        .writer_turn(self.core.store(), self.engine.as_mut())?
                } else {
                    None
                };
                Ok(self.core.invoke_in(
                    &ReviewCrypto,
                    session,
                    key,
                    verb,
                    evidence.as_ref(),
                    time,
                    writer,
                )?)
            }
            6 if m.evidence.as_deref().is_some_and(|b| {
                commonfabric_core_protocol::interaction::Signed::decode(b).is_ok()
            }) =>
            {
                let args = read_arguments(&m.arguments).ok_or(invalid)?;
                let Some(Value::Bytes(bytes)) = args.get(&1).filter(|_| args.len() == 1) else {
                    return Err(invalid.into());
                };
                let position =
                    u64::from_le_bytes(bytes.as_slice().try_into().map_err(|_| invalid)?);
                let proof = self.signed_space(
                    peer,
                    m,
                    SpaceVerbId::Recover,
                    content_hash(&m.arguments),
                    time,
                )?;
                self.core
                    .recover(&proof, session, position, Some(&proof.evidence()), time)?;
                self.core
                    .store()
                    .space_receipt(actor, self.target(m.handler), key)?
                    .ok_or_else(|| {
                        commonfabric_core_store::binding::Error::Format("Missing recovery receipt")
                            .into()
                    })
            }
            19 | 20 => {
                use commonfabric_core_identity::{Delegation, Revocation};
                let args = read_arguments(&m.arguments).ok_or(invalid)?;
                let Some(Value::Bytes(bytes)) = args.get(&1).filter(|_| args.len() == 1) else {
                    return Err(invalid.into());
                };
                if !peer.active() {
                    return Err(ReasonClass::ENDED.into());
                }
                if session.acts_for {
                    return Err(ReasonClass::SCOPE.into());
                }
                if actor.0 != self.core.space_id() {
                    return Err(invalid.into());
                }
                if m.handler == SpaceVerbId::RecordDelegation as u32 {
                    let link = Delegation::decode(bytes).map_err(|_| invalid)?;
                    if link.issuer.digest() != actor.0 || link.verify(time as u64).is_err() {
                        return Err(invalid.into());
                    }
                    // The lifetime has no reason of its own yet (change 1.1b in
                    // docs/plans/runtime-layers/01-reasons.md).
                    if !peer.verified.accepts(&link) {
                        return Err(ReasonClass::Policy.into());
                    }
                    if self.core.store().delegation_recorded(actor, link.id)? {
                        return Err(ReasonClass::Guard.into());
                    }
                    Ok(self.core.change_delegation(
                        session,
                        SpaceVerbId::RecordDelegation,
                        time,
                        |tx| tx.record_delegation(&link),
                    )?)
                } else {
                    let proof = Revocation::decode(bytes).map_err(|_| invalid)?;
                    let chain = peer.verified.chain();
                    if proof.issuer.digest() != actor.0
                        || proof.verify(chain, time as u64, |_| false).is_err()
                    {
                        return Err(invalid.into());
                    }
                    Ok(self.core.change_delegation(
                        session,
                        SpaceVerbId::RevokeDelegation,
                        time,
                        |tx| tx.revoke_delegation(&proof, chain),
                    )?)
                }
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
                // RULING-PENDING(IDENT-26) Private names take precedence
                // for their issuer. A bounded unname cannot fall through
                // to the shared namespace.
                let existing = self
                    .core
                    .store()
                    .read(|s| s.private_binding(actor, &name))?
                    .map(|(_, c)| c);
                let floor = peer.verified.write_bound();
                let class = if target.is_none() {
                    if let Some(floor) = &floor {
                        let labels =
                            commonfabric_core_store::labels::LabelStore::open(self.core.store())
                                .map_err(|_| ReasonClass::Policy)?;
                        let shape = labels
                            .class_shape(existing.unwrap_or(0))
                            .ok_or(ReasonClass::Policy)?;
                        let label = commonfabric_core_kernel::Label {
                            confidentiality: shape.confidentiality().to_vec(),
                            ..Default::default()
                        };
                        if !commonfabric_core_kernel::can_write(floor, &label) {
                            return Err(ReasonClass::Policy.into());
                        }
                    }
                    existing
                } else if let Some(floor) = floor {
                    Some(self.core.admin_class(floor)?)
                } else {
                    None
                };
                Ok(self
                    .core
                    .change_name(actor, role, &name, target, class, time)?)
            }
            _ => {
                self.admin(peer, m, branch, compiled)?;
                match branch {
                    Some(id) => self.branch_receipt(actor, id, &m.client_event_id)?,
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
