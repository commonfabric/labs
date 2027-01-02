//! Persists space-instance calls and their authority in the batch transaction.

mod delegation;
pub mod follow;
pub(crate) mod genesis;
pub mod leases;
pub(crate) mod replay;
pub mod writer_audit;

pub use genesis::Genesis;

use commonfabric_core_identity::{DelegationId, MAX_DELEGATION_CHAIN_LEN};
use commonfabric_core_ir::identity::Id;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    binding::{Error, Result, Snapshot, Store, Writer},
    events::{AdmittedEvent, EventTarget, PrincipalId, find_retry},
    invitations::{self, InvitationId, Issue, PresentedDigest, Redeemed, Settings},
    log::{EventOutcome, LoggedArgument, LoggedEvent},
    members::{Cause, Evidence, Role, Subject},
    schema::{
        Value,
        outcome::{Disposition, Minted, Positions, Shown},
    },
    sequencer::{BatchOptions, BatchReport, EventOverlay, QueuedEvent, Sequencer, SpacePositions},
    two_commit::SpaceId,
};

pub use crate::schema::outcome::Outcome as RecordedOutcome;

use crate::schema::admin::SpaceVerb;
pub use crate::schema::admin::Surface;
use commonfabric_core_kernel::trusted::interaction::{Act, ActRefusal, permits};

/// Only the verb compared with the signed terms can supply a mutation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Permitted<'a> {
    space: SpaceId,
    verb: SpaceVerb<'a>,
}

impl<'a> Permitted<'a> {
    pub fn check(
        space: SpaceId,
        verb: SpaceVerb<'a>,
        role: Option<Role>,
        shown: &[Act],
    ) -> std::result::Result<Self, ActRefusal> {
        let change = Act {
            space,
            verb: verb.id() as u32,
            terms: verb.arguments(),
        };
        permits(&change, role == Some(Role::Owner), shown)?;
        Ok(Self { space, verb })
    }
}

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS event_provenance(
    ingress INTEGER PRIMARY KEY, delegate BLOB NOT NULL CHECK(length(delegate)=32),
    delegation_ids BLOB NOT NULL);
CREATE TRIGGER IF NOT EXISTS retire_provenance AFTER DELETE ON events BEGIN
    DELETE FROM event_provenance WHERE ingress=OLD.ingress;
END;
CREATE TABLE IF NOT EXISTS review_nonces(
    nonce BLOB PRIMARY KEY CHECK(length(nonce)=32), space BLOB NOT NULL,
    principal BLOB NOT NULL, verb INTEGER NOT NULL, expires INTEGER NOT NULL,
    consumed INTEGER, evidence BLOB, surface INTEGER) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS nonce_expiry ON review_nonces(expires);
CREATE TABLE IF NOT EXISTS delegations(
    issuer BLOB NOT NULL, id BLOB NOT NULL, statement BLOB NOT NULL,
    PRIMARY KEY(issuer,id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS revocations(
    issuer BLOB NOT NULL, target BLOB NOT NULL, statement BLOB NOT NULL,
    PRIMARY KEY(issuer,target)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS space_admin(
    batch INTEGER NOT NULL, actor BLOB NOT NULL, change BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS admin_batch ON space_admin(batch);
CREATE INDEX IF NOT EXISTS admin_removal ON space_admin(change)
    WHERE substr(change,1,8)=x'81a652656d6f7665';
CREATE TABLE IF NOT EXISTS merge_replay(
    branch INTEGER NOT NULL, step INTEGER NOT NULL, outcome BLOB NOT NULL,
    PRIMARY KEY(branch,step)) WITHOUT ROWID;";

/// Finds the record of one removal. Every such record starts with the eight bytes here,
/// which select the small index of the removals. The journal also has each creation.
const REMOVAL: &str = "SELECT 1 FROM space_admin
    WHERE change=? AND substr(change,1,8)=x'81a652656d6f7665' LIMIT 1";

/// Principal and ordered delegation chain supplied by the authenticated host.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    pub delegate: PrincipalId,
    pub delegation_ids: Vec<DelegationId>,
}

/// Review challenge bound to one session principal, space and permanent verb.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewNonce {
    pub nonce: [u8; 32],
    pub space: SpaceId,
    pub principal: PrincipalId,
    pub verb: u32,
    pub expires_at_ms: i64,
}

/// The host verifies the signed fields before submitting the action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedReview {
    pub nonce: [u8; 32],
    pub evidence: Evidence,
}

/// Admission and digest of the sanitized arguments. Only digests enter the
/// log for space-instance calls. The host keeps raw secrets out of admission.
pub struct SpaceEvent<'a> {
    pub signer: Option<&'a crate::signers::SignedBy>,
    pub admission: &'a AdmittedEvent,
    pub space: SpaceId,
    pub arguments_digest: [u8; 32],
    pub now_ms: i64,
    pub review: Option<VerifiedReview>,
    pub provenance: Option<&'a Provenance>,
}

/// Result and allocations released by a committed space-instance verb.
pub struct SpaceResult {
    pub result: Shown<Value>,
    pub minted: Vec<Minted>,
}

impl From<Value> for SpaceResult {
    fn from(value: Value) -> Self {
        Self {
            result: Shown::Value(value),
            minted: vec![],
        }
    }
}

/// A space-instance handler's access to the current SQLite transaction.
pub struct SpaceTransaction<'a, 'db> {
    pub writer: &'a Writer<'db>,
    pub positions: &'a SpacePositions,
    event: &'a SpaceEvent<'a>,
    batch_time_ms: i64,
}

pub(crate) type Settlement<'a> =
    Box<dyn FnOnce(&Writer<'_>, &mut LoggedEvent, &SpacePositions) -> Result<()> + 'a>;

pub(crate) fn attach_provenance(
    options: &mut BatchOptions<'_>,
    ingress: u64,
    provenance: Option<Provenance>,
) {
    let plane = options.write_plane.take();
    options.write_plane = Some(Box::new(move |writer, records| {
        if let Some(proof) = &provenance {
            writer.record_provenance(ingress, proof)?;
        }
        if let Some(write) = plane {
            write(writer, records)?;
        } else if !records.is_empty() {
            return Err(Error::Format("Missing space plane writer"));
        }
        Ok(())
    }));
}

impl Sequencer<'_> {
    /// Commits one admitted space verb with its overlay, receipt, provenance
    /// and optional nonce. A refused overlay skips the handler. An error
    /// aborts the entire batch. Release the admission after settlement.
    pub fn submit_space(
        &mut self,
        event: &SpaceEvent<'_>,
        overlay: EventOverlay,
        mut options: BatchOptions<'_>,
        apply: impl FnOnce(&SpaceTransaction<'_, '_>) -> Result<SpaceResult>,
    ) -> Result<BatchReport> {
        let admission = event.admission;
        if let Some(proof) = event.signer {
            let id = admission.ingress();
            if options
                .signer_keys
                .insert(id, Box::new(proof.key))
                .is_some()
                || options
                    .signatures
                    .insert(id, proof.signature.clone())
                    .is_some()
            {
                return Err(Error::Format("Duplicate space invocation signer"));
            }
        }
        let key = admission
            .retry_key
            .as_ref()
            .ok_or(Error::Format("Missing client event identifier"))?;
        options.coarse_time_ms = options
            .coarse_time_ms
            .max(self.coarse_time_ms())
            .max(event.now_ms);
        let batch_time_ms = options.coarse_time_ms;
        let input = QueuedEvent {
            ingress: admission.ingress(),
            principal: admission.principal().0,
            target: admission.target().encode(),
            retry_key: Some(key.clone()),
            arguments: vec![LoggedArgument {
                value: event.arguments_digest.to_vec(),
                label: 0,
            }],
            plan_hash: [0; 32],
            admitted_at_ms: batch_time_ms,
            random_seed: [0; 32],
            evidence: event.review.map(|review| {
                let mut bytes = vec![review.evidence.surface as u8];
                bytes.extend_from_slice(&review.evidence.digest);
                bytes
            }),
            provenance: None,
        };
        attach_provenance(&mut options, admission.ingress(), event.provenance.cloned());
        self.submit_one(
            input,
            overlay,
            options,
            Box::new(move |writer, logged, positions| {
                genesis::check_space(writer.db(), event.space)?;
                let applied = logged.outcome.applied();
                writer
                    .space_changes
                    .replace(Some(replay::Changes::new(event, applied)));
                let disposition = if applied {
                    let tx = SpaceTransaction {
                        writer,
                        positions,
                        event,
                        batch_time_ms,
                    };
                    if let Some(review) = event.review {
                        tx.consume(review)?;
                    }
                    let result = apply(&tx)?;
                    Disposition::Committed {
                        positions: Positions {
                            space: positions.space_position,
                            user: None,
                        },
                        result: result.result,
                        minted: result.minted,
                    }
                } else {
                    match &logged.outcome {
                        EventOutcome::Refused(reason) => reason.clone().disposition(),
                        EventOutcome::Invocation { receipt, .. } => receipt.disposition.clone(),
                        _ => return Err(Error::Format("Missing space refusal")),
                    }
                };
                logged.outcome = EventOutcome::Invocation {
                    receipt: Box::new(RecordedOutcome {
                        not_kept: vec![],
                        observation: None,
                        event: Some(key.clone()),
                        request: None,
                        generation: positions.generation,
                        disposition,
                    }),
                    applied,
                };
                Ok(())
            }),
        )
    }
}

impl Store {
    /// Looks up the exact CALL-23 receipt under the STORE-15 retry scope.
    pub fn space_receipt(
        &self,
        actor: PrincipalId,
        target: EventTarget,
        client_event_id: &[u8],
    ) -> Result<Option<RecordedOutcome>> {
        let Some((_, bytes)) = find_retry(self.db(), actor, target, client_event_id)? else {
            return Ok(None);
        };
        match EventOutcome::decode(&bytes)? {
            EventOutcome::Invocation { receipt, .. }
                if receipt.event.as_deref() == Some(client_event_id) =>
            {
                Ok(Some(*receipt))
            }
            _ => Err(Error::Format("Invalid space receipt")),
        }
    }

    /// Returns the public delegation record for an event visible to the caller.
    pub fn event_provenance(&self, ingress: u64) -> Result<Option<Provenance>> {
        self.db()
            .query(
                "SELECT delegate,delegation_ids FROM event_provenance WHERE ingress=?",
                [ingress as i64],
                |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)),
            )?
            .pop()
            .map(|(delegate, bytes)| {
                Ok(Provenance {
                    delegate: PrincipalId(delegate),
                    delegation_ids: rmp_serde::from_slice(&bytes)
                        .map_err(|_| Error::Format("Invalid delegation chain"))?,
                })
            })
            .transpose()
    }

    /// Persists a challenge after the host checks the session and verb.
    pub fn issue_review_nonce(&mut self, nonce: ReviewNonce, now_ms: i64) -> Result<()> {
        self.register_nonce(nonce, now_ms, false)
    }

    /// An authenticated act can arrive again. Keep its original consumption.
    pub fn register_act(&mut self, nonce: ReviewNonce, now_ms: i64) -> Result<()> {
        self.register_nonce(nonce, now_ms, true)
    }

    fn register_nonce(&mut self, nonce: ReviewNonce, now_ms: i64, retry: bool) -> Result<()> {
        if nonce.expires_at_ms < now_ms {
            return Err(Error::Format("Expired review nonce"));
        }
        self.write(|w| {
            w.write_op(|db| {
                genesis::check_space(db, nonce.space)?;
                db.execute("DELETE FROM review_nonces WHERE expires<?", [now_ms])?;
                let inserted = db.execute(
                    "INSERT INTO review_nonces(nonce,space,principal,verb,expires)
                 VALUES(?,?,?,?,?) ON CONFLICT(nonce) DO NOTHING",
                    params![
                        nonce.nonce,
                        nonce.space,
                        nonce.principal.0,
                        nonce.verb,
                        nonce.expires_at_ms
                    ],
                )?;
                if inserted == 0 && !retry {
                    return Err(Error::Format("Duplicate review nonce"));
                }
                Ok(())
            })
        })
    }

    /// Returns a live, unconsumed challenge for evidence verification.
    pub fn review_nonce(&self, nonce: [u8; 32], now_ms: i64) -> Result<Option<ReviewNonce>> {
        Ok(self
            .db()
            .query(
                "SELECT space,principal,verb,expires FROM review_nonces
            WHERE nonce=? AND expires>=? AND consumed IS NULL",
                params![nonce, now_ms],
                |r| {
                    Ok(ReviewNonce {
                        nonce,
                        space: r.get(0)?,
                        principal: PrincipalId(r.get(1)?),
                        verb: r.get(2)?,
                        expires_at_ms: r.get(3)?,
                    })
                },
            )?
            .pop())
    }
}

impl Writer<'_> {
    /// Mark the retry record of a consumed application gesture for
    /// SERVER-48 repair if the process exits before the journal append.
    pub fn record_reviewed_origin(&self, ingress: u64) -> Result<()> {
        self.write_op(|db| {
            // Install the repair index atomically with its first receipt. Spaces
            // without reviewed actions need no extra schema page on cold reads.
            db.batch(
                "CREATE TABLE IF NOT EXISTS reviewed_origins(ingress INTEGER PRIMARY KEY);
            CREATE TRIGGER IF NOT EXISTS retire_reviewed_origin AFTER DELETE ON events BEGIN
                DELETE FROM reviewed_origins WHERE ingress=OLD.ingress;
            END;",
            )?;
            db.execute("INSERT INTO reviewed_origins VALUES(?)", [ingress as i64])?;
            Ok(())
        })
    }

    /// Records the limits with which the scan `ingress` runs.
    pub fn record_scan_limits(&self, ingress: u64, name: &[u8; 32], limits: &[u8]) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT OR REPLACE INTO scan_limits VALUES(?,?,?)",
                params![ingress as i64, name, limits],
            )?;
            Ok(())
        })
    }

    /// Attaches IDENT-16 provenance in a batch plane writer, including
    /// ordinary pattern events. The event's principal identifies the issuer.
    pub fn record_provenance(&self, ingress: u64, proof: &Provenance) -> Result<()> {
        self.write_op(|db| {
            if !(1..=MAX_DELEGATION_CHAIN_LEN).contains(&proof.delegation_ids.len()) {
                return Err(Error::Format("Invalid delegation chain length"));
            }
            let ids = rmp_serde::to_vec(&proof.delegation_ids)
                .map_err(|_| Error::Format("Invalid delegation chain"))?;
            if db.execute(
                "INSERT INTO event_provenance SELECT ingress,?,? FROM events
                WHERE ingress=? AND outcome IS NOT NULL",
                params![proof.delegate.0, ids, ingress as i64],
            )? != 1
            {
                return Err(Error::Format("Missing committed event"));
            }
            Ok(())
        })
    }
}

impl SpaceTransaction<'_, '_> {
    fn actor(&self) -> PrincipalId {
        self.event.admission.principal()
    }

    fn direct(&self) -> Result<()> {
        if self.event.provenance.is_some() {
            return Err(Error::Format("Direct session required"));
        }
        Ok(())
    }

    fn consume(&self, review: VerifiedReview) -> Result<()> {
        self.direct()?;
        self.writer.write_op(|db| {
            let count = db.execute(
                "UPDATE review_nonces SET consumed=?,evidence=?,surface=?
                 WHERE nonce=? AND space=? AND principal=? AND verb=?
                 AND expires>=? AND consumed IS NULL",
                params![
                    self.event.admission.ingress() as i64,
                    review.evidence.digest,
                    review.evidence.surface as u8,
                    review.nonce,
                    self.event.space,
                    self.actor().0,
                    self.event.admission.target().handler,
                    self.event.now_ms,
                ],
            )?;
            if count != 1 {
                return Err(Error::Format("Invalid review nonce"));
            }
            Ok(())
        })
    }

    fn reviewed(&self, allowed: Permitted<'_>) -> Result<Evidence> {
        if allowed.space != self.event.space
            || allowed.verb.id() as u32 != self.event.admission.target().handler
        {
            return Err(Error::Format("Act does not match event"));
        }
        self.event
            .review
            .map(|r| r.evidence)
            .ok_or(Error::Format("Review required"))
    }

    /// Grants or revokes a role on behalf of a reviewed owner.
    pub fn set_member(&self, allowed: Permitted<'_>) -> Result<()> {
        let evidence = self.reviewed(allowed)?;
        self.writer.require_owner(self.actor())?;
        self.writer
            .set_reviewed_member(self.actor(), allowed, evidence, None)
    }

    /// Removes only the caller's own grant.
    pub fn leave(&self) -> Result<()> {
        self.writer.leave(self.actor(), None)
    }

    /// Issues reviewed terms with the client's digest for an open invitation.
    pub fn invite(&self, allowed: Permitted<'_>, settings: Settings) -> Result<()> {
        self.reviewed(allowed)?;
        let SpaceVerb::Invite(args) = allowed.verb else {
            return Err(Error::Format("Invitation required"));
        };
        let issue = Issue {
            issuer: self.actor(),
            acts_for: false,
            id: args.id,
            role: args.role,
            addressee: args.addressee,
            max_uses: args.max_uses,
            expires_at_ms: args.expires_at_ms,
            note: args.note.to_owned(),
            space_name: args.space_name.map(str::to_owned),
            inviter_name: args.inviter_name.map(str::to_owned),
            reviewed: Some(invitations::Review {
                role: args.role,
                addressee: args.addressee,
                max_uses: args.max_uses,
                expires_at_ms: args.expires_at_ms,
                space_name: args.space_name.map(str::to_owned),
                inviter_name: args.inviter_name.map(str::to_owned),
                shows_member_access: true,
            }),
        };

        if args.secret.is_some_and(|s| !issue.accepts_secret(s)) {
            return Err(Error::Format("Invalid invitation secret"));
        }
        let digest = args
            .secret
            .map(|s| invitations::digest(self.event.space, args.id, s));
        invitations::issue(
            self.writer,
            self.event.space,
            issue,
            digest,
            settings,
            self.event.now_ms,
        )
    }

    /// Withdraws an invitation in the owner's event.
    pub fn withdraw(&self, id: InvitationId) -> Result<()> {
        invitations::withdraw(self.writer, self.actor(), id)
    }

    /// Redeems the authenticated principal's first use or returns its original grant.
    pub fn redeem(&self, id: InvitationId, digest: Option<PresentedDigest>) -> Result<Redeemed> {
        invitations::redeem(
            self.writer,
            self.event.space,
            self.actor(),
            id,
            digest,
            self.event.now_ms,
        )
    }
}

/// Durable directory transitions for rebuilding the host's instance and
/// lineage views. The physical rows and the transition share a writer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AdminChange {
    Install {
        lineage: [u8; 32],
        plan: [u8; 32],
        bundle: Option<[u8; 32]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        writer_changes: Option<writer_audit::WriterChanges>,
    },
    Instantiate {
        id: [u8; 32],
        lineage: [u8; 32],
        root: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delegate: Option<PrincipalId>,
    },
    Bind {
        instance: [u8; 32],
        input: u32,
    },
    Remove([u8; 32]),
    Forget([u8; 32]),
    Branch {
        id: u64,
        base: u64,
    },
    Merge(u64),
    Discard(u64),
    Delete,
}

impl SpaceTransaction<'_, '_> {
    /// Records an admitted transition alongside any instance writes in this batch.
    pub fn record_admin(&self, change: AdminChange) -> Result<()> {
        self.writer
            .record_admin(self.positions.batch, self.actor(), change)
    }
}

/// Membership effects of an application event. The template's consumed
/// claim and the changes share the event's transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandlerChange {
    Reviewed(Permitted<'static>, Evidence),
    Leave,
}

impl Writer<'_> {
    /// Applies an admitted space call in the batch that wrote the handler's rows.
    pub fn apply_membership(
        &self,
        actor: PrincipalId,
        batch: u64,
        changes: &[(commonfabric_core_ir::plan::PlanHash, HandlerChange)],
    ) -> Result<()> {
        // The caller acts under the role held before any of this event's
        // writes, even when one of them changes the caller's own role.
        if changes
            .iter()
            .any(|(_, c)| matches!(c, HandlerChange::Reviewed(..)))
        {
            self.require_owner(actor)?;
        }
        for &(plan, change) in changes {
            let plan = plan.0;
            match change {
                HandlerChange::Leave => self.leave(actor, Some(plan)),
                HandlerChange::Reviewed(allowed, evidence) => {
                    genesis::check_space(self.db(), allowed.space)?;
                    match allowed.verb {
                        SpaceVerb::Delete(_) => {
                            self.record_admin(batch, actor, AdminChange::Delete)
                        }
                        _ => self.set_reviewed_member(actor, allowed, evidence, Some(plan)),
                    }
                }
            }?;
        }
        Ok(())
    }

    fn require_owner(&self, actor: PrincipalId) -> Result<()> {
        if invitations::records::own_role(self.db(), actor)? != Some(Role::Owner) {
            return Err(Error::Format("Owner required"));
        }
        Ok(())
    }

    fn set_reviewed_member(
        &self,
        actor: PrincipalId,
        allowed: Permitted<'_>,
        evidence: Evidence,
        pattern: Option<[u8; 32]>,
    ) -> Result<()> {
        let (subject, role) = match allowed.verb {
            SpaceVerb::Grant(subject, role) => (subject, Some(role)),
            SpaceVerb::Revoke(subject) => (subject, None),
            _ => return Err(Error::Format("Membership change required")),
        };
        self.change_member(
            Some(actor),
            subject,
            role,
            if role.is_some() {
                Cause::Grant
            } else {
                Cause::Revoke
            },
            Some(evidence),
            None,
            pattern,
        )
    }

    /// Removes only the caller's own grant.
    fn leave(&self, actor: PrincipalId, pattern: Option<[u8; 32]>) -> Result<()> {
        if invitations::records::own_role(self.db(), actor)?.is_none() {
            return Err(Error::Format("Missing personal entry"));
        }
        self.change_member(
            Some(actor),
            Subject::Principal(actor),
            None,
            Cause::Leave,
            None,
            None,
            pattern,
        )
    }
}

impl Writer<'_> {
    /// The sequencer writes the final verdict before applying dependent instance changes.
    pub fn applied_batch(&self, ingress: u64, actor: PrincipalId) -> Result<Option<u64>> {
        self.write_op(|db| {
            let (batch, outcome) = db
                .query(
                    "SELECT batch,outcome FROM events WHERE ingress=? AND principal=?",
                    params![i64::from_le_bytes(ingress.to_le_bytes()), actor.0],
                    |r| Ok((r.get::<_, u64>(0)?, r.get::<_, Vec<u8>>(1)?)),
                )?
                .pop()
                .ok_or(Error::Format("Missing application event"))?;
            Ok(EventOutcome::decode(&outcome)?.applied().then_some(batch))
        })
    }

    /// Records the child in the same directory journal as signed creations.
    pub fn record_admin(&self, batch: u64, actor: PrincipalId, change: AdminChange) -> Result<()> {
        self.record_space_change(|| replay::Mutation::Admin(actor, change.clone()));
        self.write_op(|db| {
            let bytes = change.encode()?;
            // Stores with batch as the primary key need a row per change.
            if db.execute("INSERT OR IGNORE INTO space_admin VALUES(?,?,?)", params![batch, actor.0, &bytes])? == 0 {
                db.batch("ALTER TABLE space_admin RENAME TO single_admin;
                    CREATE TABLE space_admin(batch INTEGER NOT NULL, actor BLOB NOT NULL, change BLOB NOT NULL);
                    INSERT INTO space_admin SELECT * FROM single_admin ORDER BY batch;
                    DROP TABLE single_admin;
                    CREATE INDEX admin_batch ON space_admin(batch);
                    CREATE INDEX admin_removal ON space_admin(change)
                        WHERE substr(change,1,8)=x'81a652656d6f7665';")?;
                db.execute("INSERT INTO space_admin VALUES(?,?,?)",params![batch,actor.0,bytes])?;
            }
            Ok(())
        })
    }
}

impl AdminChange {
    fn encode(&self) -> Result<Vec<u8>> {
        rmp_serde::to_vec(self).map_err(|_| Error::Format("Invalid administration record"))
    }
}

impl Snapshot<'_> {
    /// Whether an event removed this instance from the space, whose store keeps its
    /// record and its rows.
    pub fn removed_instance(&self, id: Id) -> Result<bool> {
        let removal = AdminChange::Remove(*id.as_bytes()).encode()?;
        let found = self.db().query(REMOVAL, [removal], |_| Ok(()))?;
        Ok(!found.is_empty())
    }
}

impl Store {
    /// Returns the ordered suffix after a host's last projected batch.
    pub fn admin_changes(&self, after: u64) -> Result<Vec<(u64, PrincipalId, AdminChange)>> {
        self.db()
            .query(
                "SELECT batch,actor,change FROM space_admin WHERE batch>? ORDER BY batch,rowid",
                [after],
                |r| Ok((r.get(0)?, PrincipalId(r.get(1)?), r.get::<_, Vec<u8>>(2)?)),
            )?
            .into_iter()
            .map(|(batch, actor, bytes)| {
                Ok((
                    batch,
                    actor,
                    rmp_serde::from_slice(&bytes)
                        .map_err(|_| Error::Format("Invalid administration record"))?,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The journal grows with each instance and each binding of the space.
    #[test]
    fn a_removed_instance_is_found_without_the_rest_of_the_journal() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
        let [kept, gone] = [[200; 32], [7; 32]];
        store
            .write(|writer| {
                for instance in [kept, gone] {
                    let bound = AdminChange::Bind { instance, input: 1 };
                    writer.record_admin(1, PrincipalId([1; 32]), bound)?;
                }
                writer.record_admin(1, PrincipalId([1; 32]), AdminChange::Forget(kept))?;
                writer.record_admin(1, PrincipalId([1; 32]), AdminChange::Remove(gone))
            })
            .unwrap();
        let removed = |id| store.read(|snapshot| snapshot.removed_instance(Id::from_bytes(id)));
        assert!(!removed(kept).unwrap());
        assert!(removed(gone).unwrap());
        let steps = store.read(|snapshot| {
            let explain = format!("EXPLAIN QUERY PLAN {REMOVAL}");
            let step = |row: &rusqlite::Row<'_>| row.get::<_, String>(3);
            snapshot.db().query(&explain, [vec![0u8]], step)
        });
        let search = "SEARCH space_admin USING COVERING INDEX admin_removal (change=?)";
        assert_eq!(steps.unwrap(), [search]);
    }
}
