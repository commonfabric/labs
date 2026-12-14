//! Module 25 operations on the reserved instance. The directory supplies
//! the authenticated scope, provenance and source observations under the
//! writer lock. All mutations settle through the space sequencer.

mod cutover;
pub use cutover::*;
mod publication;
mod views;

use commonfabric_core_ir::{bundle::content_hash, plan::LineageId};
use commonfabric_core_store::{
    binding::{self, Error},
    events::EventTarget,
    schema::{
        Value,
        outcome::{Disposition, Outcome, Reason, ReasonClass},
    },
    space::{AdminChange, SpaceTransaction},
};

pub use commonfabric_core_store::space::follow::{
    Audience, Follow, Mode, Origin, Settings, StandingScope, Status, Target,
};
pub use publication::*;
pub use views::*;

use super::{
    PrincipalId, SPACE_INSTANCE, Session, SpaceInstance, not_found, projection,
    transaction::Invocation,
};
use crate::upgrade::follow::Installer;

type Hash = [u8; 32];

/// Permanent handler numbers extend the reserved interface independently
/// of the exhaustive reviewed-verb and administration dispatch tables.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Verb {
    Publish = 21,
    Retract,
    Deprecate,
    HandOver,
    Follow,
    Unfollow,
    Apply,
}

/// Field order determines ABI field numbers, starting at one.
pub type Columns = &'static [(&'static str, &'static str)];

const STATEMENT: Columns = &[("statement", "bytes")];

pub const VERBS: &[(&str, Verb, Columns)] = &[
    (
        "publish",
        Verb::Publish,
        &[("statement", "bytes"), ("audience?", "enum")],
    ),
    ("retract", Verb::Retract, STATEMENT),
    ("deprecate", Verb::Deprecate, STATEMENT),
    ("hand-over", Verb::HandOver, STATEMENT),
    (
        "follow",
        Verb::Follow,
        &[
            ("lineage?", "bytes"),
            ("sourceSpace?", "bytes"),
            ("publisher?", "bytes"),
            ("mode", "enum"),
            ("holdMs", "bytes"),
            ("keepsSource", "bool"),
            ("sourceAddress?", "text"),
            ("viewerProof?", "bytes"),
        ],
    ),
    ("unfollow", Verb::Unfollow, &[("lineage?", "bytes")]),
    (
        "apply",
        Verb::Apply,
        &[
            ("lineage", "bytes"),
            ("number?", "bytes"),
            ("deprecation?", "bytes"),
        ],
    ),
];

/// Authenticated host input. The scope check includes both the owner
/// role and this exact verb. The call carries the delegate for IDENT-16.
#[derive(Clone, Copy)]
pub struct Event<'a> {
    pub session: Session,
    pub key: &'a [u8],
    pub now_ms: i64,
    pub permitted: bool,
}

/// Only the host resolves readable reference homes for a standing follow.
pub enum Selection<'a> {
    Lineage(Target),
    Standing {
        existing: &'a [Target],
    },
    ScopedStanding {
        scope: StandingScope,
        existing: &'a [Target],
    },
}

/// An explicit apply selects a release or a signed deprecation by digest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Apply {
    Release(u64),
    Replacement(Hash),
}

/// Inputs for the host's staged upgrade, evaluated on the owner's event.
pub struct Upgrade {
    pub actor: PrincipalId,
    pub lineage: LineageId,
    pub target: Apply,
    pub follow: Option<Follow>,
    pub current: Option<super::Saved>,
}

/// The host supplies the verified plan at the end of a successful
/// cutover. Only material present in this transaction may become live.
pub struct Applied<'a> {
    pub plan: &'a commonfabric_core_verify::VerifiedPlan<'a>,
    pub bundle: Option<Hash>,
}

/// A host refusal aborts all writes before its receipt is settled.
#[derive(Debug)]
pub enum Failure {
    Refused(ReasonClass),
    Store(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Store(error)
    }
}

enum Start {
    Settled(Outcome),
    Fresh(Box<Invocation>),
}

impl SpaceInstance {
    fn start(&mut self, event: Event<'_>, verb: Verb, digest: Hash) -> binding::Result<Start> {
        let actor = event.session.principal;
        let Some(role) = self.role(actor) else {
            return Ok(Start::Settled(not_found(event.key)));
        };
        if !(16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&event.key.len())
            || self.call.as_ref().is_some_and(|c| c.key != event.key)
        {
            let mut out = not_found(event.key);
            out.disposition = Disposition::Refused {
                reason: Reason::new(ReasonClass::Invalid),
            };
            return Ok(Start::Settled(out));
        }
        let target = EventTarget {
            instance: self
                .call
                .as_ref()
                .map_or_else(|| content_hash(SPACE_INSTANCE.as_bytes()), |c| c.instance),
            handler: verb as u32,
            owning_row: None,
        };
        let publishing = matches!(
            verb,
            Verb::Publish | Verb::Retract | Verb::Deprecate | Verb::HandOver
        );
        let delegated = self
            .call
            .as_ref()
            .and_then(|c| c.provenance.as_ref())
            .is_some();
        let refusal = if publishing && (event.session.acts_for || delegated || !role.is_owner()) {
            Some(ReasonClass::Guard)
        } else if !role.is_owner() || !event.permitted || event.session.acts_for != delegated {
            Some(ReasonClass::Policy)
        } else {
            None
        };
        if let Some(mut out) = self.store.space_receipt(actor, target, event.key)? {
            if refusal.is_some() {
                out.disposition = Disposition::Undisclosed;
            }
            return Ok(Start::Settled(out));
        }
        let call =
            self.handler_invocation(actor, target.handler, Some(event.key), digest, event.now_ms)?;
        if let Some(reason) = refusal {
            return self.refuse_follow(&call, reason).map(Start::Settled);
        }
        Ok(Start::Fresh(Box::new(call)))
    }

    fn refuse_follow(
        &mut self,
        call: &Invocation,
        reason: ReasonClass,
    ) -> binding::Result<Outcome> {
        let result = call.submit(&mut self.store, None, Some(reason), |_| unreachable!());
        if matches!(result, Err(Error::CommitOutcomeIndeterminate)) {
            self.fenced = true;
        }
        result
    }

    fn settle(
        &mut self,
        call: Invocation,
        run: impl FnOnce(&SpaceTransaction<'_, '_>) -> Result<Value, Failure>,
    ) -> binding::Result<Outcome> {
        let mut refused = None;
        let outcome = call.submit(&mut self.store, None, None, |tx| match run(tx) {
            Ok(value) => Ok(value),
            Err(Failure::Store(error)) => Err(error),
            Err(Failure::Refused(class)) => {
                refused = Some(class);
                Err(Error::Format("Refused follow operation"))
            }
        });
        match (outcome, refused) {
            (Err(Error::Format("Refused follow operation")), Some(class)) => {
                self.refuse_follow(&call, class)
            }
            (Err(Error::CommitOutcomeIndeterminate), _) => {
                self.fenced = true;
                Err(Error::CommitOutcomeIndeterminate)
            }
            (result, _) => result,
        }
    }

    fn active_follow(&self, lineage: LineageId) -> binding::Result<Option<Follow>> {
        Ok(self
            .store
            .list_follows()?
            .into_iter()
            .find(|f| f.target.lineage == lineage.0 && f.status == Status::Active))
    }

    /// Records a new issuer and retires any prior follow atomically.
    pub fn follow(
        &mut self,
        event: Event<'_>,
        selection: Selection<'_>,
        settings: Settings,
    ) -> binding::Result<Outcome> {
        let mut bytes = vec![settings.mode as u8, settings.keeps_source.into()];
        bytes.extend(settings.hold_ms.to_le_bytes());
        if let Selection::Lineage(t) = selection {
            bytes.extend(t.lineage);
            bytes.extend(t.source_space);
            bytes.extend(t.publisher.0);
        }
        if let Selection::ScopedStanding { scope, .. } = selection {
            bytes.extend(
                scope
                    .source_space
                    .ok_or(Error::Format("Missing standing source"))?,
            );
            bytes.extend(
                scope
                    .publisher
                    .ok_or(Error::Format("Missing standing publisher"))?
                    .0,
            );
        }
        let call = match self.start(event, Verb::Follow, content_hash(&bytes))? {
            Start::Settled(out) => return Ok(out),
            Start::Fresh(call) => *call,
        };
        let mut installers = None;
        if let Selection::Lineage(t) = selection
            && let Some(old) = self.active_follow(LineageId(t.lineage))?
        {
            installers = Some(self.transfer(old, event.session.principal)?);
        }
        self.settle(call, |tx| {
            if let Some(rows) = installers {
                projection::publish(tx.writer, projection::INSTALLERS, rows)?;
            }
            match selection {
                Selection::Lineage(target) => {
                    Ok(Value::Bytes(tx.record_follow(target, settings)?.to_vec()))
                }
                Selection::ScopedStanding { scope, existing } => {
                    tx.record_standing_follow(scope, settings, existing)?;
                    Ok(Value::Unit)
                }
                Selection::Standing { existing } => {
                    tx.record_standing_follow(StandingScope::default(), settings, existing)?;
                    Ok(Value::Unit)
                }
            }
        })
    }

    /// Withdraws just the selected follow. Ending a standing follow leaves
    /// the per-lineage follows it created in force.
    pub fn unfollow(
        &mut self,
        event: Event<'_>,
        lineage: Option<LineageId>,
    ) -> binding::Result<Outcome> {
        let call = match self.start(
            event,
            Verb::Unfollow,
            lineage.map_or_else(|| content_hash(&[]), |l| content_hash(&l.0)),
        )? {
            Start::Settled(out) => return Ok(out),
            Start::Fresh(call) => *call,
        };
        if let Some(l) = lineage {
            let Some(old) = self.active_follow(l)? else {
                return self.refuse_follow(&call, ReasonClass::Guard);
            };
            let rows = self.transfer(old, event.session.principal)?;
            self.settle(call, |tx| {
                tx.unfollow_lineage(l.0)?;
                projection::publish(tx.writer, projection::INSTALLERS, rows)?;
                Ok(Value::Unit)
            })
        } else {
            if !self
                .store
                .list_standing_follows()?
                .iter()
                .any(|s| s.status == Status::Active)
            {
                return self.refuse_follow(&call, ReasonClass::Guard);
            }
            self.settle(call, |tx| {
                tx.unfollow_standing()?;
                Ok(Value::Unit)
            })
        }
    }

    // Store a transfer once per retired follow. Rules installed by other
    // follows of the same lineage keep their own installer (VIEW-67).
    fn transfer(&self, old: Follow, owner: PrincipalId) -> binding::Result<projection::Rows> {
        let mut rows = projection::load(&self.store, projection::INSTALLERS)?;
        rows.insert(
            old.follow_id,
            projection::row(
                old.follow_id,
                old.origin.position,
                Value::Bytes(owner.0.to_vec()),
            ),
        );
        Ok(rows)
    }

    /// Resolves a rule's durable installer after withdrawal or replacement.
    pub fn rule_installer(&self, installer: Installer) -> binding::Result<Installer> {
        let Installer::Follow(id) = installer else {
            return Ok(installer);
        };
        let Some(row) = projection::get(&self.store, projection::INSTALLERS, id)? else {
            return Ok(installer);
        };
        let Some(Value::Bytes(bytes)) = row.fields.get(&1) else {
            return Err(Error::Format("Missing installer"));
        };
        Ok(Installer::Principal(PrincipalId(
            bytes
                .as_slice()
                .try_into()
                .map_err(|_| Error::Format("Invalid installer"))?,
        )))
    }

    /// Runs the host's immediate upgrade in this event's transaction. Only
    /// the owner's exact retry key can reuse a decision. The automatic
    /// occasion's ingress and cached refusal never enter this lookup.
    pub fn apply<'a>(
        &mut self,
        event: Event<'_>,
        lineage: LineageId,
        target: Apply,
        install: impl FnOnce(&SpaceTransaction<'_, '_>, Upgrade) -> Result<Applied<'a>, Failure>,
    ) -> binding::Result<Outcome> {
        let mut bytes = lineage.0.to_vec();
        match target {
            Apply::Release(n) => bytes.extend(n.to_le_bytes()),
            Apply::Replacement(digest) => bytes.extend(digest),
        }
        let call = match self.start(event, Verb::Apply, content_hash(&bytes))? {
            Start::Settled(out) => return Ok(out),
            Start::Fresh(call) => *call,
        };
        let follow = self.active_follow(lineage)?;
        if match target {
            Apply::Release(n) => n <= follow.map_or(0, |f| f.installed_number),
            Apply::Replacement(_) => follow.is_some_and(|f| f.replacement_applied),
        } {
            return self.refuse_follow(&call, ReasonClass::Guard);
        }
        let request = Upgrade {
            actor: event.session.principal,
            lineage,
            target,
            follow,
            current: self.admin.current(lineage),
        };
        let mut installed = None;
        let out = self.settle(call, |tx| {
            let applied = install(tx, request)?;
            let next = applied.plan.header.lineage;
            let hash = applied.plan.hash();
            if (next == lineage) != matches!(target, Apply::Release(_))
                || !tx.writer.has_plan(hash)?
            {
                return Err(Failure::Refused(ReasonClass::Guard));
            }
            tx.record_admin(AdminChange::Install {
                lineage: next.0,
                plan: hash.0,
                bundle: applied.bundle,
            })?;
            installed = Some((next, hash, applied.bundle, tx.positions.batch));
            Ok(Value::Unit)
        })?;
        if let Disposition::Committed { .. } = out.disposition {
            let (next, hash, bundle, batch) =
                installed.ok_or(Error::Format("Missing applied plan"))?;
            self.admin
                .applied_release(event.session.principal, next, hash, bundle, batch)?;
        }
        Ok(out)
    }
}
