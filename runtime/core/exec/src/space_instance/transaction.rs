//! Couples a directory invocation to its durable decision and authority changes.

use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_store::{
    binding::{self, Error, Store},
    events::{
        Admission, AdmissionConfig, AdmittedEvent, EventTarget, IngressReservations, ReadAdmission,
    },
    log::{EventOutcome, RefusalReason},
    schema::{
        Value,
        outcome::{Disposition, Outcome, Reason, ReasonClass},
    },
    sequencer::{BatchOptions, EventOverlay, Sequencer},
    space::{Provenance, SpaceEvent, SpaceResult, SpaceTransaction, VerifiedReview},
};

use super::{PrincipalId, SpaceInstance, SpaceVerbId};

/// Authenticated facts of a space event. The host drops wire arguments before
/// admission and retains only their digest here.
#[derive(Clone)]
pub struct Call {
    pub instance: [u8; 32],
    pub key: Vec<u8>,
    pub digest: [u8; 32],
    pub created: i64,
    pub provenance: Option<Provenance>,
}

pub type IngressJournal = fn(&std::path::Path, u64) -> binding::Result<()>;

impl SpaceInstance {
    /// Mirrors new ingress reservations into the directory restore journal
    /// before handing them to the sequencer.
    pub fn set_ingress_journal(&mut self, journal: IngressJournal) {
        self.journal = Some(journal);
    }

    pub(super) fn reserve(&mut self) -> binding::Result<ReadAdmission> {
        self.reserve_block(AdmissionConfig {
            block_size: 1.try_into().unwrap(),
            ..Default::default()
        })
    }

    /// Reserves the next application block while the writer is idle.
    pub fn reserve_application(
        &mut self,
        config: AdmissionConfig,
    ) -> binding::Result<ReadAdmission> {
        if self.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        // Charge the checkpoint and next WAL header to the reservation turn.
        self.store.backfill_wal()?;
        self.reserve_block(config)
    }

    fn reserve_block(&mut self, config: AdmissionConfig) -> binding::Result<ReadAdmission> {
        let store = &mut self.store;
        let path = store.path().to_owned();
        let append = |bound| self.journal.map_or(Ok(()), |f| f(&path, bound));
        let block =
            IngressReservations::open(store, config.block_size, 0, append)?.take_block(store)?;
        ReadAdmission::open(store, config, block)
    }
}

pub(super) struct Invocation {
    pub entry: AdmittedEvent,
    call: Call,
    signer: Option<Box<commonfabric_core_store::signers::SignedBy>>,
    space: [u8; 32],
    time: i64,
    admission: Option<ReadAdmission>,
}

impl Invocation {
    pub(super) fn set_proof(
        &mut self,
        signer: Option<Box<commonfabric_core_store::signers::SignedBy>>,
        provenance: Option<Provenance>,
    ) {
        self.signer = signer;
        self.call.provenance = provenance;
    }

    pub fn event(&self, review: Option<VerifiedReview>) -> SpaceEvent<'_> {
        SpaceEvent {
            admission: &self.entry,
            signer: self.signer.as_deref(),
            space: self.space,
            now_ms: self.time,
            arguments_digest: self.call.digest,
            provenance: self.call.provenance.as_ref(),
            review,
        }
    }

    pub fn submit(
        &self,
        store: &mut Store,
        review: Option<VerifiedReview>,
        refusal: Option<ReasonClass>,
        run: impl FnOnce(&SpaceTransaction<'_, '_>) -> binding::Result<Value>,
    ) -> binding::Result<Outcome> {
        self.submit_in(
            store,
            review,
            refusal
                .map(|class| {
                    Reason::from_class(class)
                        .ok_or(binding::Error::Format("Missing kernel refusal"))
                })
                .transpose()?,
            None,
            run,
        )
    }

    /// Commits a change that the caller then applies to its own state. The
    /// sequencer records a commit above the page bound as refused (STORE-83),
    /// and the caller must not apply that one.
    pub(super) fn commit(
        &self,
        store: &mut Store,
        run: impl FnOnce(&SpaceTransaction<'_, '_>) -> binding::Result<Value>,
    ) -> binding::Result<()> {
        match self.submit(store, None, None, run)?.disposition {
            Disposition::Committed { .. } => Ok(()),
            _ => Err(Error::WalBudgetExceeded),
        }
    }

    pub(super) fn submit_in(
        &self,
        store: &mut Store,
        review: Option<VerifiedReview>,
        refusal: Option<Reason>,
        state: Option<&mut commonfabric_core_store::sequencer::SequencerState>,
        run: impl FnOnce(&SpaceTransaction<'_, '_>) -> binding::Result<Value>,
    ) -> binding::Result<Outcome> {
        let decision = refusal.map_or_else(
            || EventOutcome::Accepted(vec![]),
            |r| EventOutcome::Refused(RefusalReason::Denied(r)),
        );
        let mut seq = match state {
            Some(state) => Sequencer::resume(store, state),
            None => Sequencer::open(store, Default::default())?,
        };
        self.submit_overlay(&mut seq, review, EventOverlay::new(decision), run)
    }

    pub(super) fn submit_overlay(
        &self,
        seq: &mut Sequencer<'_>,
        review: Option<VerifiedReview>,
        overlay: EventOverlay,
        run: impl FnOnce(&SpaceTransaction<'_, '_>) -> binding::Result<Value>,
    ) -> binding::Result<Outcome> {
        let report = seq.submit_space(
            &self.event(review),
            overlay,
            BatchOptions::default(),
            |tx| run(tx).map(SpaceResult::from),
        )?;
        match report.outcomes.into_iter().next() {
            Some((_, EventOutcome::Invocation { receipt, .. })) => Ok(*receipt),
            _ => Err(Error::Format("Missing space outcome")),
        }
    }
}

impl Drop for Invocation {
    fn drop(&mut self) {
        if let Some(admission) = &mut self.admission {
            admission.release(&self.entry);
        }
    }
}

impl SpaceInstance {
    /// The directory installs the authenticated call while dispatching a verb.
    pub fn set_call(&mut self, call: Option<Call>) {
        self.call = call;
        self.signer = None;
    }

    /// Associate a verified session key only with this dispatch. Internal
    /// invocations without a call do not inherit the outer signer.
    pub fn set_authenticated_call(
        &mut self,
        call: Call,
        signer: Option<commonfabric_core_store::signers::SignedBy>,
    ) {
        self.call = Some(call);
        self.signer = signer.map(Box::new);
    }

    pub(super) fn invocation(
        &mut self,
        actor: PrincipalId,
        verb: SpaceVerbId,
        key: Option<&[u8]>,
        digest: [u8; 32],
        time: i64,
    ) -> binding::Result<Invocation> {
        self.handler_invocation(actor, verb as u32, key, digest, time)
    }

    pub(super) fn handler_invocation(
        &mut self,
        actor: PrincipalId,
        handler: u32,
        key: Option<&[u8]>,
        digest: [u8; 32],
        time: i64,
    ) -> binding::Result<Invocation> {
        let mut admission = self.reserve()?;
        let mut invocation = self.admit_call(actor, handler, key, digest, time, &mut admission)?;
        invocation.admission = Some(admission);
        Ok(invocation)
    }

    pub(super) fn admit_call(
        &mut self,
        actor: PrincipalId,
        handler: u32,
        key: Option<&[u8]>,
        digest: [u8; 32],
        time: i64,
        admission: &mut ReadAdmission,
    ) -> binding::Result<Invocation> {
        let mut call = self.call.clone().unwrap_or_else(|| Call {
            instance: content_hash(super::SPACE_INSTANCE.as_bytes()),
            key: key.unwrap_or_default().to_vec(),
            digest,
            created: time,
            provenance: None,
        });
        let target = EventTarget {
            instance: call.instance,
            handler,
            owning_row: None,
        };
        if call.key.is_empty() {
            let next = self
                .store
                .reader()?
                .read(|s| Ok(s.image_positions()?.batch + 1))?;
            call.key =
                content_hash(&[b"cf/internal/".as_slice(), &next.to_le_bytes()].concat()).to_vec();
        }
        let Some(Admission::New(entry)) =
            admission.admit(actor, target, Some(call.key.clone()), call.created, time)?
        else {
            return Err(Error::Format("Space event already settled or expired"));
        };
        Ok(Invocation {
            signer: self.call.as_ref().and(self.signer.as_ref()).cloned(),
            entry,
            call,
            time,
            space: self.space_id(),
            admission: None,
        })
    }

    /// Records a refusal without consuming a review or changing the space.
    pub fn refuse(
        &mut self,
        actor: PrincipalId,
        verb: SpaceVerbId,
        class: ReasonClass,
        time: i64,
    ) -> binding::Result<Outcome> {
        self.refuse_reason(
            actor,
            verb,
            Reason::from_class(class).ok_or(binding::Error::Format("Missing kernel refusal"))?,
            time,
        )
    }

    pub fn refuse_reason(
        &mut self,
        actor: PrincipalId,
        verb: SpaceVerbId,
        reason: Reason,
        time: i64,
    ) -> binding::Result<Outcome> {
        self.invocation(actor, verb, None, [0; 32], time)?
            .submit_in(
                &mut self.store,
                None,
                Some(reason),
                None,
                |_| unreachable!(),
            )
    }

    /// Submits the signed home-space statement and its receipt in one batch.
    pub fn change_delegation(
        &mut self,
        session: super::Session,
        verb: SpaceVerbId,
        time: i64,
        change: impl FnOnce(&SpaceTransaction<'_, '_>) -> binding::Result<()>,
    ) -> binding::Result<Outcome> {
        if session.acts_for {
            let scope = ReasonClass::SCOPE;
            return self.refuse(session.principal, verb, scope, time);
        }
        if session.principal.0 != self.space_id()
            || !matches!(
                verb,
                SpaceVerbId::RecordDelegation | SpaceVerbId::RevokeDelegation
            )
        {
            return self.refuse(session.principal, verb, ReasonClass::Invalid, time);
        }
        self.invocation(session.principal, verb, None, [0; 32], time)?
            .submit(&mut self.store, None, None, |tx| {
                change(tx)?;
                Ok(Value::Unit)
            })
    }

    /// Binds a readable target or releases a binding under the writer lock.
    pub fn change_name(
        &mut self,
        actor: PrincipalId,
        role: super::Role,
        name: &str,
        target: Option<commonfabric_core_ir::identity::Id>,
        existence: Option<u32>,
        time: i64,
    ) -> binding::Result<Outcome> {
        use commonfabric_core_store::names::Change;
        let verb = if target.is_some() {
            SpaceVerbId::Name
        } else {
            SpaceVerbId::Unname
        };
        let call = self.invocation(actor, verb, None, [0; 32], time)?;
        let result = call.submit(&mut self.store, None, None, |tx| {
            // RULING-PENDING(IDENT-26) Private names and their labels
            // share the same writer turn and invocation receipt.
            let change = if let Some(class) = existence {
                if (target.is_some() && !role.can_write()) || !role.can_read() {
                    Change::Denied
                } else {
                    tx.writer.private_name(actor, name, target, class)?
                }
            } else if target.is_some() {
                tx.writer.bind_name(actor, role, name, target)?
            } else {
                tx.writer.release_name(actor, role, name)?
            };
            match change {
                Change::Applied => Ok(Value::Unit),
                _ => Err(Error::Format("Name unavailable")),
            }
        });
        match result {
            Err(Error::Format("Name unavailable")) => call.submit(
                &mut self.store,
                None,
                Some(ReasonClass::Guard),
                |_| unreachable!(),
            ),
            r => r,
        }
    }
}

impl SpaceInstance {
    /// When the oldest batch that this space keeps was written. Returns nothing if
    /// it keeps only the newest one, which stays at any age.
    pub fn oldest_history_ms(&self) -> binding::Result<Option<i64>> {
        use commonfabric_core_store::log;
        self.store.read(|s| {
            let floor = log::history_floor(s)?.max(1);
            if floor >= s.image_positions()?.batch {
                return Ok(None);
            }
            log::batch_time(s, floor).map(Some)
        })
    }

    /// Advances a bounded amount of history on a writer turn. A branch pins
    /// its base, a request pins the batch that sent it until its answer is
    /// applied or it expires, and clock skew extends the lifetime of every
    /// retry key. Returns whether the oldest kept batch is a newer one now.
    pub fn retain_outcomes(&mut self, now_ms: i64, lead: u64) -> binding::Result<bool> {
        use commonfabric_core_store::{binding::Retention, history::Branch, log, outbox};
        let window = AdmissionConfig::default()
            .retry_window_ms
            .saturating_add(lead);
        let old = |time| time < now_ms.saturating_sub_unsigned(window);
        if !self.oldest_history_ms()?.is_some_and(old) {
            return Ok(false);
        }
        let floor = self.store.read(log::history_floor)?.max(1);
        let mut keep_from = self.store.read(|s| Ok(s.image_positions()?.batch))?;
        if let Some(owner) = self.owners().next() {
            const INVALID_PIN: Error = Error::Format("Cannot read retention pins");
            for id in self.branch_ids(owner).map_err(|_| INVALID_PIN)? {
                if let Some(branch) =
                    Branch::open_current(&self.store, owner, id).map_err(|_| INVALID_PIN)?
                {
                    keep_from = keep_from.min(branch.base_batch());
                }
            }
        }
        if let Some(batch) = self.store.read(|s| outbox::oldest_unanswered(s, now_ms))? {
            keep_from = keep_from.min(batch);
        }
        let mut reached = floor;
        for _ in 0..2 {
            let progress = self.store.retain_and_reclaim(Retention {
                now_ms,
                keep_from,
                retry_window_ms: window,
                vacuum_pages: 4,
            })?;
            self.admin.retain_receipts(progress.history_floor);
            reached = progress.history_floor;
            if progress.retry_pending || progress.history_floor >= keep_from {
                break;
            }
        }
        Ok(reached > floor)
    }
}
