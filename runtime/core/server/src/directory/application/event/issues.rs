//! Evaluates the trigger queries of `once` and `agent` calls, each as the
//! principal that its events run as. Marker rows and handler writes share the
//! sequencer transaction.
use super::super::demand::Reader;
use super::*;
use crate::{
    directory::{
        catalog::{PendingRule, RuleCut},
        restore::{self, DeferredScan, Holder},
        routing::{HeldBy, RuleWriter},
    },
    exec_core::reads_call,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    demand::Consumer,
    firing::{self, Allowance, HOP_LIMIT, Marker, Outcome, Passes, Used},
    issues::{self, Failure, RowSteps, Sent, Turn},
    outbox::idempotency_key,
};
use commonfabric_core_kernel::{FactoredLabel, LabelDictionary};
use commonfabric_core_store::schema::Value as Stored;
use commonfabric_core_verify::VerifiedPlan;
use std::{
    collections::{BTreeSet, btree_map::Entry},
    sync::Arc,
    time::Instant,
};

mod round;
mod settled;
mod sources;
use round::Round;
pub(in crate::directory) use settled::RuleKey;
pub(in crate::directory::application) use settled::Settled;
use settled::{Cause, Due, Taken};

/// The identity, row, argument and label of each event, and the rows that failed,
/// in a form that does not depend on the dictionary that numbered the labels.
type Comparable = (
    Vec<(Id, Option<Id>, Option<Stored>, Option<FactoredLabel>)>,
    Vec<(Id, Failure)>,
);

fn comparable(
    plan: &ExecutablePlan,
    rule: RuleId,
    sent: &Result<Sent, Failure>,
    labels: &LabelDictionary,
) -> Result<Comparable, Failure> {
    let argument = plan.handlers[&plan.rules[&rule].handler].argument_row_type;
    let sent = sent.as_ref().map_err(|&failure| failure)?;
    let event = |e: &issues::Event| {
        let value = client::encode_field(plan, argument, &e.value).ok();
        let label = labels.resolve(&e.value.label).ok().cloned();
        (e.marker, e.owner, value, label)
    };
    let events = sent.events.iter().map(event).collect();
    Ok((events, sent.failed.clone()))
}

struct LocalScan {
    batch: u64,
    /// Whose commit asked for the scan.
    writer: RuleWriter,
    retained: Option<DeferredScan>,
    deferred: BTreeSet<Vec<u8>>,
    unseen: BTreeSet<Vec<u8>>,
    failed: BTreeSet<u32>,
    unfinished: restore::Unfinished,
}

/// A rule that takes the rows of `list` one at a time, during one evaluation.
struct Listed {
    list: RelationId,
    begun: bool,
    /// The rows with an event over its allowance.
    held: BTreeSet<Id>,
    /// The rows with an event that a later pass sends.
    later: BTreeSet<Id>,
    /// The rows with an event that another cause sends. That cause does not know
    /// them after a restart, so every evaluation takes them until then.
    others: BTreeSet<Id>,
    /// Where the list goes on, if the last turn did not reach its end.
    left: Option<settled::After>,
}

impl Listed {
    fn new(steps: RowSteps) -> Self {
        Self {
            list: steps.relation,
            begun: false,
            held: BTreeSet::new(),
            later: BTreeSet::new(),
            others: BTreeSet::new(),
            left: None,
        }
    }
}

/// The principal that a rule's events run as (VIEW-90).
#[derive(Clone, Copy)]
struct Runner<'a> {
    actor: PrincipalId,
    /// The session with which the rule reads: the server's own for a creator.
    peer: Option<&'a Peer>,
    /// Whether the instance's creator has lost the access that the rule needs.
    /// The person who caused the evaluation then finds the events to refuse.
    stopped: bool,
}

/// The person whose act caused an evaluation, with their session.
type Person<'a> = (PrincipalId, Option<&'a Peer>);

/// Chooses who runs a rule, or none where that person cannot run it now. There
/// is no `person` where the one who caused the evaluation may not write.
fn runner<'a>(
    rule: &RulePrincipal,
    creator: Option<(PrincipalId, &'a Peer)>,
    person: Option<Person<'a>>,
) -> Option<Runner<'a>> {
    let personal = firing::personal(rule);
    if let Some((actor, peer)) = creator.filter(|_| !personal) {
        return Some(Runner {
            actor,
            peer: Some(peer),
            stopped: false,
        });
    }
    person.map(|(actor, peer)| Runner {
        actor,
        peer,
        stopped: !personal,
    })
}

/// Why the commit of a rule's event was refused, or none where it applied.
fn refusal(outcome: &EventOutcome) -> Option<ReasonClass> {
    match outcome {
        o if o.applied() => None,
        EventOutcome::Refused(reason) => match reason.clone().disposition() {
            Disposition::Refused { reason } => Some(reason.class()),
            _ => Some(ReasonClass::Policy),
        },
        _ => Some(ReasonClass::Policy),
    }
}

impl InstancePlan {
    /// Whether `view` reads a call in the user scope. A person's first read of
    /// such a call sends its event (LANG-136).
    pub(in crate::directory) fn sends_on_read(&self, view: ViewId) -> bool {
        self.plan.rules.iter().any(|(&id, rule)| {
            matches!(
                rule.principal,
                RulePrincipal::Writer {
                    scope: Scope::PerUser,
                    ..
                }
            ) && reads_call(&self.plan, view, id)
        })
    }
}

impl super::super::Subscription {
    pub(in crate::directory) fn user_issues(
        &self,
        live: &Live,
        peer: &Peer,
    ) -> Option<([u8; 32], InstancePlan, ViewId)> {
        let installed = self.current(live, peer, None)?;
        installed
            .sends_on_read(self.window.slot)
            .then(|| (self.instance(), installed, self.window.slot))
    }
}

/// Whether `plan` has a `once` or `agent` call whose scope passes `scoped` and
/// whose events run as a person, or as the creator where not `personal`.
fn runs(plan: &ExecutablePlan, personal: bool, scoped: impl Fn(Scope) -> bool) -> bool {
    plan.rules.values().any(|rule| {
        matches!(rule.principal, RulePrincipal::Writer { scope, .. } if scoped(scope))
            && firing::personal(&rule.principal) == personal
    })
}

// The target pins the affected instance and plan. A restricted session
// requires its live chain and can never recover as an unrestricted writer.
const ISSUE_SCAN: u32 = u32::MAX - 4;
const RESTRICTED_SCAN: u32 = u32::MAX - 3;

/// How long the last change of another space waits before it looks again whether
/// the events of earlier changes have been sent, in milliseconds.
const OLDER_ISSUES: u64 = 1_000;

impl Live {
    pub(super) fn stage_issues(
        &mut self,
        source: &QueuedEvent,
        person: Person<'_>,
        instance: [u8; 32],
        installed: &InstancePlan,
        overlay: &mut EventOverlay,
    ) -> HostResult<bool> {
        let plan = (&**installed.plan, installed.hash);
        self.stage_issue_scan(source, person, instance, plan, overlay)
    }

    /// Scans the state that a creation writes. The event of a `once` in the
    /// new instance follows the commit that first gives it a value, and that
    /// can be the creating commit (LANG-136).
    pub(super) fn stage_created_issues(
        &mut self,
        source: &QueuedEvent,
        person: Person<'_>,
        effects: &Effects,
        overlay: &mut EventOverlay,
    ) -> HostResult<bool> {
        let Some((instance, plan)) = effects.created() else {
            return Ok(false);
        };
        self.stage_issue_scan(source, person, instance, plan, overlay)
    }

    fn stage_issue_scan(
        &mut self,
        source: &QueuedEvent,
        (person, peer): Person<'_>,
        instance: [u8; 32],
        (plan, hash): (&ExecutablePlan, PlanHash),
        overlay: &mut EventOverlay,
    ) -> HostResult<bool> {
        if !overlay.commit_decision.applied()
            || !plan
                .rules
                .values()
                .any(|r| matches!(r.principal, RulePrincipal::Writer { .. }))
        {
            return Ok(false);
        }
        // The answer to a request that nobody waits for lends no authority.
        let answer = self.application.response_writer.as_ref();
        let limited = answer.is_some_and(|writer| peer.is_none() && writer.session.is_some());
        let handler = if limited || RuleWriter::new(person, peer).session.is_some() {
            RESTRICTED_SCAN
        } else {
            ISSUE_SCAN
        };
        self.stage_internal((source, person), instance, hash.0, handler, overlay)?;
        Ok(true)
    }

    /// Complete the scan only after all its marker transactions commit.
    /// A restart partway through skips every already materialized key.
    pub(in crate::directory) fn drain_issues(
        self,
        peer: Option<&Peer>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool)> {
        self.drain_issue_scan(None, peer, settings)
    }

    /// Takes up the deadlines of the scans that wait for an allowance. Returns
    /// whether other scans wait, which run when the directory opens the space.
    pub(in crate::directory) fn restore_scans(&mut self) -> HostResult<bool> {
        let mut waiting = false;
        for entry in self.reader.borrow_mut().read(pending_internal)? {
            if !matches!(entry.event.target().handler, ISSUE_SCAN | RESTRICTED_SCAN) {
                continue;
            }
            let ingress = entry.event.ingress();
            if let Some(scan) = self.core.store().deferred_scan(ingress)? {
                let scan: DeferredScan = rmp_serde::from_slice(&scan)?;
                self.application
                    .issue_deadlines
                    .insert(ingress, scan.deadline);
            } else {
                waiting = true;
            }
        }
        Ok(waiting)
    }

    pub(in crate::directory) fn drain_issue_scan(
        self,
        retry: Option<u64>,
        peer: Option<&Peer>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool)> {
        self.publish_together(settings, |live| live.scan_issues(retry, peer, settings))
    }

    fn scan_issues(
        mut self,
        retry: Option<u64>,
        peer: Option<&Peer>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool)> {
        let pending = self.reader.borrow_mut().read(pending_internal)?;
        let mut changed = false;
        for entry in pending {
            let event = entry.event;
            let target = event.target();
            if !matches!(target.handler, ISSUE_SCAN | RESTRICTED_SCAN) {
                continue;
            }
            let ingress = event.ingress();
            if retry.is_some_and(|id| id != ingress)
                || retry.is_none() && self.application.issue_deadlines.contains_key(&ingress)
            {
                continue;
            }
            let mut retained = self
                .core
                .store()
                .deferred_scan(ingress)?
                .map(|bytes| rmp_serde::from_slice::<restore::DeferredScan>(&bytes))
                .transpose()?;
            if let Some(scan) = &retained
                && retry.is_none()
            {
                self.application
                    .issue_deadlines
                    .insert(ingress, scan.deadline);
                continue;
            }
            let actor = event.principal();
            let batch = entry.causing_batch.ok_or("Missing issue source")?;
            if let Some(scan) = &mut retained {
                // The server can stop before a retry has stored the events that
                // it left. What the commit has pinned and not sent is held too.
                let pinned = restore::pinned_issues(self.core.store().path(), batch)?;
                let own = |key: &Vec<u8>| key.starts_with(&target.instance);
                scan.targets.extend(pinned.into_iter().filter(own));
            }
            let peer = peer.filter(|p| p.session.principal == actor && p.active());
            let writer = RuleWriter::new(actor, peer);
            // A retry keeps the limits of the session that caused the scan, also
            // after that session has ended.
            let cause = retained.as_ref().map(|scan| scan.writer.clone());
            let ended = target.handler == RESTRICTED_SCAN && writer.session.is_none();
            let mut scan = LocalScan {
                batch,
                writer: cause.unwrap_or_else(|| match ended {
                    true => RuleWriter::ended(actor),
                    false => writer.clone(),
                }),
                unseen: retained
                    .as_ref()
                    .map(|s| s.targets.clone())
                    .unwrap_or_default(),
                failed: retained
                    .as_ref()
                    .map(|s| s.failed.clone())
                    .unwrap_or_default(),
                retained,
                deferred: Default::default(),
                unfinished: Default::default(),
            };
            let hash = PlanHash(target.owning_row.ok_or("Missing issue plan")?);
            let key = commonfabric_core_ir::identity::Id::from_bytes(target.instance);
            let installed = match self.installed_plan(key, hash)? {
                Delayed::Ready(installed) => Some(installed),
                Delayed::Refused => continue,
                Delayed::Gone => None,
            };
            let readable = self.reads_instance(key, actor)?;
            // The events of a person need that person's access. The other
            // events of the instance run as its creator.
            let admitted = readable
                && scan.retained.as_ref().is_none_or(|s| s.writer == writer)
                && (target.handler == ISSUE_SCAN
                    || peer.is_some_and(|p| {
                        p.access(&self).is_some_and(Role::can_write)
                            && p.verified.live(now()).is_ok()
                    }))
                && self.core.role(actor).is_some_and(Role::can_write);
            // No event is due for a member who may not write (VIEW-90). Somebody
            // whose access has ended since is refused.
            let denied = !admitted && self.core.role(actor).is_none_or(Role::can_write);
            let mut outcome = match &installed {
                Some(_) if !denied => "delivered",
                _ => "refused",
            };
            if let Some(installed) = installed
                && (admitted || runs(&installed.plan, false, |_| true))
            {
                let fired;
                let deferred;
                let mut round = Round::new(&self.application, scan.retained.is_none());
                (self, fired, deferred) = self.evaluate_issues(
                    (scan.writer.began(peer), admitted.then_some((actor, peer))),
                    (target.instance, &installed),
                    None,
                    (Some(&mut scan), None),
                    &mut round,
                    settings,
                )?;
                changed |= fired;
                if !scan.unseen.is_empty() {
                    restore::settle_withdrawn(self.core.store().path(), batch, &scan.unseen)?;
                }
                outcome = if !scan.failed.is_empty() {
                    "failed"
                } else if denied && runs(&installed.plan, true, |_| true) {
                    "refused"
                } else {
                    "delivered"
                };
                if let Some(deadline) = deferred {
                    let deadline = deadline.max(round.next());
                    restore::defer_scan(
                        self.core.store().path(),
                        ingress,
                        &DeferredScan {
                            writer: scan.writer.clone(),
                            deadline,
                            targets: scan.deferred,
                            failed: scan.failed,
                            unfinished: scan.unfinished,
                        },
                    )?;
                    self.application.issue_deadlines.insert(ingress, deadline);
                    if let Some(directory) = self.application.directory.upgrade() {
                        directory.schedule_issue(
                            self.core.space_id(),
                            HeldBy::Commit(ingress),
                            deadline,
                            self.application.writer.clone(),
                        );
                    }
                }
                if fired {
                    // What the events changed can evaluate rules in other
                    // spaces, also after the session has ended.
                    let writer = Some(scan.writer);
                    let outer = std::mem::replace(&mut self.application.response_writer, writer);
                    self.publish_evaluation(target.instance)?;
                    self.application.response_writer = outer;
                }
                if deferred.is_some() {
                    continue;
                }
            }
            if !admitted {
                self.abandon_turns(Some(target.instance), Cause::Commit(batch));
            }
            // A refusal settles the scan but cannot establish withdrawal.
            // Keep what runs as a person pinned to the triggering event.
            if self.core.store().holds_issues(batch)? {
                let holder = Holder::Batch(batch, target.instance);
                restore::release_creator_issues(self.core.store().path(), holder)?;
            }
            self.application.issue_deadlines.remove(&ingress);
            let mut store = self.core.into_store()?;
            store.write(|w| {
                commonfabric_core_store::events::complete_internal(
                    w,
                    event.ingress(),
                    batch,
                    outcome.as_bytes(),
                )
            })?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        Ok((self, changed))
    }
}

/// When a queued rule that did not finish runs again.
#[derive(Clone, Copy)]
pub(in crate::directory) enum RuleRetry {
    At(u64),
    /// When an instance of the space, whose plan this build refuses, may have
    /// another one (LIFE-98).
    Reopened,
}

/// A change of another space, for which rules run here.
struct Remote<'a> {
    cause: i64,
    /// The rule firings between the change and the act that started the chain.
    depth: u32,
    /// Whose commit changed it.
    writer: &'a RuleWriter,
    /// The change.
    cut: RuleCut,
    /// The spaces whose turns this evaluation has.
    held: &'a BTreeSet<SpaceId>,
    /// The other spaces that the rules have to read and that had no turn to
    /// give. The rules that need them have not run.
    busy: &'a mut BTreeSet<SpaceId>,
}

impl Live {
    /// Sends the events in the space scope that a change in another space
    /// causes. They run as the creators of their instances (VIEW-90). The caller
    /// has the turns of `held`. If a rule or its handler has to read another
    /// space that has no turn to give, the rule waits, and the result names the
    /// space (VIEW-95).
    pub(in crate::directory) fn fire_space_issues(
        self,
        cause: &PendingRule,
        peer: Option<&Peer>,
        current: bool,
        held: &BTreeSet<SpaceId>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<RuleRetry>, BTreeSet<SpaceId>)> {
        let fire = |live: Self| {
            let (live, retry, busy) =
                live.run_space_issues(cause, peer, current, held, settings)?;
            Ok((live, (retry, busy)))
        };
        let (live, (retry, busy)) = self.publish_together(settings, fire)?;
        Ok((live, retry, busy))
    }

    fn run_space_issues(
        mut self,
        cause: &PendingRule,
        peer: Option<&Peer>,
        current: bool,
        held: &BTreeSet<SpaceId>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<RuleRetry>, BTreeSet<SpaceId>)> {
        let writer = &cause.writer;
        let actor = writer.actor;
        let may_write = self.core.role(actor).is_some_and(Role::can_write)
            && (writer.session.is_none() || peer.is_some())
            && peer.is_none_or(|p| {
                p.access(&self).is_some_and(Role::can_write) && p.verified.live(now()).is_ok()
            });
        // The rows can hold a later change, which is not this person's.
        let admitted = current && may_write;
        let mut retry = None;
        let served = self.application.served_causes.contains(&cause.id);
        let mut unrun = !current && !served;
        // Whether a rule here can send events that run as this person.
        let mut asked = false;
        let mut waiting = BTreeSet::new();
        let mut busy = BTreeSet::new();
        let mut round = Round::new(&self.application, false);
        let mut instances: Vec<_> = self.core.rule_instances().map(|i| i.instance_id).collect();
        let first = self.application.next_instance.take();
        if let Some(first) = instances.iter().position(|id| Some(*id) == first) {
            instances.rotate_left(first);
        }
        let mut watching = BTreeSet::new();
        let mut unknown = BTreeSet::new();
        for id in instances {
            let Some(row) = self.reader.borrow_mut().read(|s| s.instance(id))? else {
                continue;
            };
            let installed = self.installed_plan(id, row.plan)?;
            let readable = self.reads_instance(id, actor)?;
            let person = (admitted && readable).then_some((actor, peer));
            let personal =
                |plan: &ExecutablePlan| runs(plan, true, |scope| scope == Scope::PerSpace);
            let mut fires = |plan: &ExecutablePlan| {
                let personal = personal(plan);
                unrun |= personal && !admitted && !served;
                // A writer can be between its commit and the queue. This is
                // certain with the turn of the source.
                if personal && may_write && !current && !served && !held.contains(&cause.cut.source)
                {
                    busy.insert(cause.cut.source);
                }
                personal && person.is_some() || runs(plan, false, |_| true)
            };
            let installed = match installed {
                Delayed::Ready(installed) => installed,
                other => {
                    // What the rules read stays recorded for the plan's return.
                    unknown.insert(*id.as_bytes());
                    if matches!(other, Delayed::Refused) {
                        let plan = self.core.executable_bytes(row.plan)?;
                        let plan = plan.and_then(|bytes| declared(row.plan, &bytes));
                        if plan.is_none_or(|plan| fires(&plan)) {
                            waiting.insert(*id.as_bytes());
                        }
                    }
                    continue;
                }
            };
            watching.extend(sources::watching(id, &installed.plan));
            if !fires(&installed.plan) {
                continue;
            }
            asked |= person.is_some() && personal(&installed.plan);
            // A later change refuses the events that still wait to run as a
            // person, so these do not wait for another round (VIEW-95).
            if round.is_over() && (person.is_none() || !personal(&installed.plan)) {
                self.application.next_instance.get_or_insert(id);
                retry = Some(now());
                continue;
            }
            let target = *id.as_bytes();
            let occupied = busy.len();
            let changed;
            let deferred;
            (self, changed, deferred) = self.evaluate_issues(
                (writer.began(peer), person),
                (target, &installed),
                None,
                (
                    None,
                    Some(Remote {
                        cause: cause.id,
                        depth: cause.depth,
                        writer,
                        cut: cause.cut,
                        held,
                        busy: &mut busy,
                    }),
                ),
                &mut round,
                settings,
            )?;
            retry = retry.into_iter().chain(deferred).min();
            if busy.len() > occupied {
                // It runs before the others can end the round in which the
                // space that it needs is reserved.
                self.application.next_instance.get_or_insert(id);
            }
            if changed {
                self.publish_evaluation(target)?;
            }
        }
        // An event that an earlier change caused can make another one due that
        // runs as a person. It can only run as this one (VIEW-95).
        if asked {
            let older = self.core.store().older_issues(cause.id)?;
            if older.iter().any(|instance| !waiting.contains(instance)) {
                retry = retry.into_iter().chain([now() + OLDER_ISSUES]).min();
            }
        }
        if admitted && busy.is_empty() && waiting.is_empty() {
            self.application.served_causes.insert(cause.id);
        }
        self.forget_sources(&watching, &unknown)?;
        if let Some(at) = retry {
            return Ok((self, Some(RuleRetry::At(at.max(round.next()))), busy));
        }
        if !busy.is_empty() {
            return Ok((self, None, busy));
        }
        self.application.served_causes.remove(&cause.id);
        if !admitted {
            self.abandon_turns(None, Cause::Rule(cause.id));
        }
        if !self.core.store().queued_issues(cause.id)?.is_empty() {
            let holder = Holder::Cause(cause.id);
            restore::release_creator_issues(self.core.store().path(), holder)?;
        }
        // A newer projection may have withdrawn a deferred candidate. One of
        // an instance that did not run stays.
        let mut withdrawn = self.core.store().queued_issues(cause.id)?;
        let count = withdrawn.len();
        withdrawn.retain(|target| !waiting.contains(&target.instance));
        if unrun && count == 0 {
            withdrawn.push(EventTarget {
                instance: self.instance,
                handler: ISSUE_SCAN,
                owning_row: None,
            });
        }
        self = self.refuse_issues(cause, withdrawn, settings)?;
        let retry = (!waiting.is_empty()).then_some(RuleRetry::Reopened);
        Ok((self, retry, busy))
    }

    /// Whether an evaluation has to wait for one of the `busy` spaces. If the
    /// gate refuses the space that has changed, the evaluation waits until the
    /// gate admits it. Any other space that the gate refuses is unavailable.
    fn waits(&self, remote: &mut Remote<'_>, busy: &BTreeSet<SpaceId>) -> bool {
        let Some(directory) = self.application.directory.upgrade() else {
            return false;
        };
        let mut waits = busy.clone();
        waits.retain(|space| {
            !remote.held.contains(space)
                && (*space == remote.cut.source || directory.admit_local(*space).is_ok())
        });
        let waiting = !waits.is_empty();
        remote.busy.append(&mut waits);
        waiting
    }

    /// Whether this evaluation read the rows that `cut` left in its space, or no
    /// rows of that space.
    fn read_at(&self, cut: RuleCut) -> bool {
        let observed = self.application.observed.borrow();
        observed.get(&cut.source).is_none_or(|read| {
            read.cut.head().is_some_and(|head| {
                let p = head.root.positions();
                (p.generation, p.space_position) == (cut.generation, cut.position)
            })
        })
    }

    /// Settles what is left of `causes`, which a later change of the same space
    /// has replaced (VIEW-95). The evaluation for that change sends the events of
    /// the creators that they still held back.
    pub(in crate::directory) fn replace_causes(
        mut self,
        causes: &[PendingRule],
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        for cause in causes {
            self.application.served_causes.remove(&cause.id);
            if self.core.store().queued_issues(cause.id)?.is_empty() {
                continue;
            }
            let holder = Holder::Cause(cause.id);
            restore::release_creator_issues(self.core.store().path(), holder)?;
            let remaining = self.core.store().queued_issues(cause.id)?;
            self = self.refuse_issues(cause, remaining, settings)?;
        }
        Ok(self)
    }

    /// Records refusals, each for the person whose act the target waited for.
    /// That is the writer of the change for those without a record. A rule that
    /// waits for a plan is evaluated many times, so the refusal of a rule as a
    /// whole, which has no owning row, has a key that names the change.
    fn refuse_issues(
        mut self,
        cause: &PendingRule,
        targets: Vec<EventTarget>,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let RuleCut {
            source,
            generation,
            position,
        } = cause.cut;
        let numbers = [generation, position].map(u64::to_le_bytes).concat();
        let change = commonfabric_core_ir::bundle::content_hash(&[&source[..], &numbers].concat());
        for target in targets {
            let pinned = restore::pinned_writer(self.core.store().path(), target)?;
            let writer = pinned.as_ref().unwrap_or(&cause.writer);
            let actor = writer.actor;
            self = self.with_ingress()?;
            let time = self.application.sequencing.event_time(self.core.store())?;
            let admission = self.application.reserved()?.admit(
                actor,
                target,
                Some(target.owning_row.unwrap_or(change).to_vec()),
                now() as i64,
                now() as i64,
            )?;
            let entry = match admission {
                Some(Admission::New(entry)) => entry,
                // An earlier evaluation recorded it, in this admission or before.
                Some(Admission::InFlight { .. } | Admission::Redelivery { .. })
                    if target.owning_row.is_none() =>
                {
                    continue;
                }
                _ => return Err("Missing refusal ingress".into()),
            };
            let queued = entry.queue([0; 32], vec![], None, time, [0; 32]);
            let mut store = self.core.into_store()?;
            let overlay = EventOverlay::new(EventOutcome::Refused(RefusalReason::class(
                ReasonClass::Policy,
            )));
            let mut effects = Effects::default();
            effects.writer = writer.proof.clone();
            let report = commit(
                &mut store,
                &mut self.application.sequencing,
                &self.application.effects,
                None,
                queued,
                (overlay, vec![], effects),
                None,
            )?;
            let store =
                Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        Ok(self)
    }

    /// Sends the events of the calls in the user scope that `view` reads for
    /// `peer`, and publishes what they changed. The read can have been `awaited`,
    /// or its events were held. Returns whether they changed anything, and when to
    /// send those that are still held.
    pub(in crate::directory) fn fire_read_issues(
        self,
        peer: &Peer,
        (instance, installed, view): ([u8; 32], &InstancePlan, ViewId),
        awaited: bool,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        // A refusal would be recorded, and the person could write later.
        if !peer.access(&self).is_some_and(Role::can_write) {
            return Ok((self, false, None));
        }
        let actor = peer.session.principal;
        let mut round = Round::new(&self.application, awaited);
        let (mut live, changed, held) = self.evaluate_issues(
            (actor, Some((actor, Some(peer)))),
            (instance, installed),
            Some(view),
            (None, None),
            &mut round,
            settings,
        )?;
        let held = held.map(|at| at.max(round.next()));
        if changed {
            live.publish_response(instance)?;
        }
        Ok((live, changed, held))
    }

    /// Tells the operator that a rule, or some rows of its list, did not run for
    /// this principal (VIEW-95). A later commit can evaluate the same query with
    /// the same result, so only a new cause is logged.
    fn report_trigger(
        &mut self,
        instance: [u8; 32],
        installed: &InstancePlan,
        rule: RuleId,
        (actor, full): (PrincipalId, bool),
        cause: impl std::fmt::Display,
        some_rows: bool,
    ) {
        // An author names the modules of the site.
        const SITE: usize = 200;
        let key = (instance, rule, actor, full);
        let failure = (installed.hash, cause.to_string());
        let reported = &mut self.application.failed_triggers;
        if reported.get(&key) == Some(&failure) {
            return;
        }
        let site = installed
            .lock
            .as_deref()
            .and_then(|lock| PlanLock::parse(std::str::from_utf8(lock).ok()?).ok())
            .and_then(|lock| {
                let mut paths = lock.relations.active.into_iter();
                paths.find_map(|(path, number)| (number == rule.0).then_some(path))
            })
            .unwrap_or_else(|| format!("rule {}", rule.0));
        let site = site.chars().take(SITE).collect::<String>();
        let space = crate::auth::redacted_space(&self.core.space_id());
        let outcome = if some_rows {
            "Rule left out rows of its list"
        } else {
            "Rule did not run"
        };
        crate::auth::log_error(
            &format!("{outcome} for one principal in {space}"),
            format!(
                "The trigger query of {site} in plan {} failed: {}",
                crate::auth::hex(&installed.hash.0),
                failure.1
            ),
        );
        reported.insert(key, failure);
    }

    /// The rows that the trigger query of `rule` reads, and what it sends for the
    /// rows of `turn`. `whole` loads all rows of the instance.
    fn rule_events(
        &self,
        verified: &VerifiedPlan<'_>,
        peer: Option<&Peer>,
        actor: PrincipalId,
        (instance, installed): ([u8; 32], &InstancePlan),
        (rule, turn): (RuleId, &Turn),
        whole: bool,
    ) -> Option<(Projection, Result<Sent, Failure>)> {
        let named = (!whole)
            .then(|| crate::exec_core::cursor::rule(&installed.plan, rule))
            .flatten();
        let mut projected = match peer {
            Some(peer) => {
                let windows = Default::default();
                self.projection_of(peer, instance, installed, false, named, &windows, None)
            }
            None => {
                let labels = &mut LabelDictionary::new();
                let execution = self.execution();
                execution.project_with(actor, None, instance, installed, false, labels, named)
            }
        }?;
        let session = projected
            .policy
            .session(&projected.session, 0, &projected.labels);
        let (caller, _) = session.ok()?;
        if let Some(requests) = &projected.requests {
            requests.wait_over_rate();
        }
        let sent = issues::trigger(
            verified,
            &mut projected.world,
            &caller,
            &self.application.identity,
            rule,
            turn,
            &mut projected.labels,
        );
        #[cfg(feature = "measure")]
        if let (false, Ok(sent)) = (whole, &sent) {
            use crate::directory::measurement::{Observation, record};
            record(Observation::RuleRows(sent.taken));
        }
        Some((projected, sent))
    }

    /// Checks that `due` leaves out no row of the list with an event to send.
    fn check_rows(
        &self,
        verified: &VerifiedPlan<'_>,
        peer: Option<&Peer>,
        actor: PrincipalId,
        place @ (instance, _): ([u8; 32], &InstancePlan),
        rule: RuleId,
        due: &Due,
    ) -> HostResult<()> {
        let Some(owed) = self.owed_rows(instance, rule, actor, due) else {
            return Ok(());
        };
        let relation = RelationKey {
            lineage: verified.executable().header.lineage,
            relation: RelationId(rule.0),
        };
        let mut turn = Turn::default();
        while !turn.is_over() {
            let rows = self.rule_events(verified, peer, actor, place, (rule, &turn), true);
            let Some((_, Ok(sent))) = rows else {
                return Ok(());
            };
            for event in sent.events {
                let marker = event.marker.as_bytes();
                let marked = self.reader.borrow_mut().read(|s| s.get(relation, marker))?;
                assert!(
                    marked.is_some() || event.owner.is_some_and(|row| owed.contains(&row)),
                    "CF_CHECK_LOADS: no evaluation of {rule:?} is due for a row with an event"
                );
            }
            turn = sent.left;
        }
        Ok(())
    }

    /// The creator of `instance` and the server's own session for them, while
    /// they may write to the space and read the instance.
    fn creator(&mut self, instance: [u8; 32]) -> HostResult<Option<(PrincipalId, Arc<Peer>)>> {
        let id = Id::from_bytes(instance);
        let Some(creator) = self.core.instance_creator(id) else {
            return Ok(None);
        };
        if !self.core.role(creator).is_some_and(Role::can_write) {
            self.application.creators.remove(&creator);
            return Ok(None);
        }
        if !self.reads_instance(id, creator)? {
            return Ok(None);
        }
        let peer = match self.application.creators.entry(creator) {
            Entry::Occupied(peer) => peer.into_mut(),
            Entry::Vacant(slot) => slot.insert(Peer::detached(creator)?),
        };
        Ok(Some((creator, peer.clone())))
    }

    /// Evaluates the trigger queries and sends the events that have no marker, as
    /// many as the `round` and the allowance of each rule permit (VIEW-112).
    /// Returns whether this changed anything, and when to send the others.
    /// The event of the person who `began` the chain led to the evaluation, or
    /// that of `NOBODY` whose authority the chain can use. They are also the
    /// `person` whose own events it sends, unless they may not write.
    fn evaluate_issues(
        mut self,
        (began, person): (PrincipalId, Option<Person<'_>>),
        (instance, installed): ([u8; 32], &InstancePlan),
        view: Option<ViewId>,
        (mut local, mut remote): (Option<&mut LocalScan>, Option<Remote<'_>>),
        round: &mut Round,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        self.publish_due()?;
        let source = local.as_ref().map(|scan| scan.batch);
        let cause = remote.as_ref().map(|remote| remote.cause);
        let causer = local.as_ref().map(|scan| scan.writer.clone());
        let causer = causer.or_else(|| remote.as_ref().map(|remote| remote.writer.clone()));
        let mut retry = None;
        let plan = &installed.plan;
        let verified = plan.verified();

        // A read evaluates only calls in the user scope.
        let creator = match view.is_none() && runs(plan, false, |_| true) {
            true => self.creator(instance)?,
            false => None,
        };
        let creator = creator.as_ref().map(|(actor, peer)| (*actor, &**peer));
        let actors = BTreeSet::from_iter([creator.map(|c| c.0), person.map(|p| p.0)]);
        for actor in actors.into_iter().flatten() {
            self = self.prepare_actor(actor, instance, installed, settings)?;
        }
        let mut changed = false;
        let checking_withdrawal = local.as_ref().is_some_and(|scan| scan.retained.is_some());
        let mut incomplete = BTreeMap::new();
        let mut batches = settled::Batches::default();
        // The rules that take the rows of a list one at a time, with the rows that
        // wait for an allowance or for a later pass, and whether they had a turn.
        let mut lists: BTreeMap<RuleId, Option<Listed>> = BTreeMap::new();
        let cause_for = |actor| match (source, cause) {
            (Some(batch), _) => Cause::Commit(batch),
            (None, Some(id)) => Cause::Rule(id),
            (None, None) => Cause::Read(actor),
        };
        // The passes can last longer than an interval, and all of them hold the
        // space. So a rule has one allowance for all of them.
        let mut allowances = BTreeMap::new();
        let mut passes = if checking_withdrawal {
            Passes::retry(plan)
        } else {
            Passes::after(plan, remote.as_ref().map_or(0, |remote| remote.depth))
        };
        loop {
            for (&id, rule) in &plan.rules {
                let RulePrincipal::Writer { scope, agent, .. } = rule.principal else {
                    continue;
                };
                if view.is_none() && source.is_none() && scope != Scope::PerSpace {
                    continue;
                }
                if view.is_some_and(|v| scope != Scope::PerUser || !reads_call(plan, v, id)) {
                    continue;
                }
                let Some(runner) = runner(&rule.principal, creator, person) else {
                    // The next commit finds the events of the instance again.
                    // Those of a person stay with the act that caused them.
                    *incomplete.entry(rule.handler).or_insert(0usize) +=
                        usize::from(firing::personal(&rule.principal));
                    continue;
                };
                let Runner { actor, peer, .. } = runner;
                let writer = RuleWriter::new(actor, peer);
                // Some inputs load only for a session that acts as the person alone.
                let full = peer.is_some_and(|p| !p.session.acts_for && p.verified.unrestricted());
                let turn_of = cause_for(actor);
                let listed = lists.entry(id);
                let listed = listed.or_insert_with(|| RowSteps::new(plan, id).map(Listed::new));
                if listed.is_some() && passes.depth() == 0 {
                    // The rows that are left tell which events the retry is for.
                    passes.leaves(1);
                    continue;
                }
                let place = (instance, installed);
                let due = match &mut *listed {
                    // A retry owes the events that it was kept for.
                    None if checking_withdrawal => Due::Rows(Turn::default(), None),
                    listed => {
                        let (mut first, mut later) = (false, BTreeSet::new());
                        if let Some(listed) = listed {
                            first = !std::mem::replace(&mut listed.begun, true);
                            later.append(&mut listed.later);
                        }
                        let handler = EventTarget {
                            instance,
                            handler: rule.handler.0,
                            owning_row: None,
                        }
                        .encode();
                        let resumes = match (local.as_ref(), cause) {
                            (Some(scan), _) => scan.retained.as_ref().and_then(|scan| {
                                let held = scan.targets.iter().any(|key| key.starts_with(&handler));
                                let after = scan.unfinished.get(&id.0);
                                let after = after.map(|a| a.map(|id| id.map(Id::from_bytes)));
                                after.or(held.then(Default::default))
                            }),
                            (None, Some(cause)) => {
                                let held = self.core.store().queued_issues(cause)?;
                                (!held.is_empty()).then(Default::default)
                            }
                            (None, None) => None,
                        };
                        let cause = (&writer, turn_of);
                        self.rule_due(place, id, cause, (first, resumes), later, &mut batches)?
                    }
                };
                let mut failed = |live: &mut Self, cause: &dyn std::fmt::Display| {
                    live.report_trigger(instance, installed, id, (actor, full), cause, false);
                    if let Some(scan) = local.as_mut() {
                        scan.failed.insert(id.0);
                    }
                };
                let checks = crate::exec_core::cursor::check_loads();
                if checks && listed.is_some() {
                    self.check_rows(&verified, peer, actor, place, id, &due)?;
                }
                let is_settled = matches!(due, Due::Nothing(_));
                let (turn, state) = match due {
                    Due::Nothing(_) if checks && listed.is_none() => (Turn::default(), None),
                    Due::Nothing(outcome) => {
                        if let Err(failure) = outcome {
                            failed(&mut self, &failure);
                        }
                        continue;
                    }
                    Due::Rows(turn, state) => (turn, state.map(|state| *state)),
                };
                let cut = self.cut()?;
                // A durable target names the handler. Every writer rule sharing
                // it must complete on every pass to establish withdrawal.
                let attempt = checking_withdrawal.then(|| {
                    let count = incomplete.entry(rule.handler).or_insert(0usize);
                    *count += 1;
                    count
                });
                let time = now() / 1000;
                let mut elapsed = std::time::Duration::ZERO;
                let before = self.application.busy_sources.take();
                let others = self.application.remote_dependencies.take();
                let rows = binding::Reader::with_snapshot(&self.reader, time, || {
                    let turn = (id, &turn);
                    let evaluate =
                        |whole| self.rule_events(&verified, peer, actor, place, turn, whole);
                    let start = std::time::Instant::now();
                    let rows = evaluate(false);
                    elapsed = start.elapsed();
                    if crate::exec_core::cursor::check_loads() {
                        let [some, all] = [&rows, &evaluate(true)].map(|rows| {
                            let (projected, sent) = rows.as_ref()?;
                            Some(comparable(plan, id, sent, &projected.labels))
                        });
                        assert_eq!(some, all, "CF_CHECK_LOADS: events of rule {id:?}");
                    }
                    rows
                })?;
                let busy = self.application.busy_sources.replace(before);
                let read = self.application.remote_dependencies.replace(others);
                self.application.remote_dependencies.get_mut().extend(&read);
                #[cfg(test)]
                if let Some(act) = self.application.after_rule_read.take() {
                    act();
                }
                if sources::watches(rule)
                    && let Some(causer) = &causer
                {
                    let mut added = BTreeSet::new();
                    if let Some((projected, sent)) = &rows {
                        let person = sources::by_person(plan, rule, &projected.policy);
                        let open = read.is_disjoint(&self.application.remote.borrow().closed);
                        let whole = full
                            && busy.is_empty()
                            && open
                            && sent.is_ok()
                            && self.may_read_all(actor, &read);
                        let key = (instance, id, person.then_some(actor));
                        added = self.record_sources(key, read, whole)?;
                    }
                    // Where another space caused the evaluation, the rule waits
                    // for the occupied ones below.
                    let none = BTreeSet::new();
                    let occupied = if remote.is_some() { &none } else { &busy };
                    let chain = (causer, passes.depth().saturating_sub(1));
                    self.evaluate_later(&added, occupied, chain)?;
                }
                if let Some(remote) = &mut remote {
                    let mut missing = busy.clone();
                    // What a person's change made due is in the rows that this
                    // change left. A later change is not theirs.
                    if firing::personal(&rule.principal) && !self.read_at(remote.cut) {
                        missing.insert(remote.cut.source);
                    }
                    if self.waits(remote, &missing) {
                        continue;
                    }
                }
                self.application.busy_sources.get_mut().extend(busy);
                let Some((mut projected, sent)) = rows else {
                    let cause = if full {
                        "the rows could not be loaded for the principal it runs as"
                    } else {
                        "the rows could not be loaded without the person's own session"
                    };
                    failed(&mut self, &cause);
                    continue;
                };
                let requests = projected.requests.take();
                if let Some(requests) = &requests {
                    let waiting = requests.take_waiting();
                    restore::record_causes(self.core.store(), &waiting, began)?;
                }
                let Sent {
                    events,
                    failed: rows,
                    left,
                    responses,
                    ..
                } = match sent {
                    Ok(sent) => sent,
                    Err(Failure::Waiting) => continue,
                    Err(failure) => {
                        failed(&mut self, &failure);
                        // The rows that the query reads decide what it costs.
                        if !checking_withdrawal && matches!(failure, Failure::Bound(..)) {
                            let rule = (instance, installed);
                            self.settle_rule(rule, id, actor, (cut, Err(failure)), &projected)?;
                        }
                        continue;
                    }
                };
                // A person can become able to read a row without a change to it.
                // What a row costs stays the same until its rows change.
                let settles = (rows.iter()).all(|(_, why)| matches!(why, Failure::Bound(..)));
                // A row that failed says nothing about the events of the others.
                // The bound of a row changes with the length of the list, which
                // is no new cause.
                let failures = rows.iter().map(|(_, failure)| failure);
                let failures = failures.filter(|failure| **failure != Failure::Waiting);
                let causes = failures.map(|failure| match failure {
                    Failure::Bound(limit, _) => format!("it passed the {} bound", limit.name()),
                    failure => failure.to_string(),
                });
                let causes = BTreeSet::from_iter(causes);
                if rows.is_empty() {
                    self.application
                        .failed_triggers
                        .remove(&(instance, id, actor, full));
                } else if !causes.is_empty() {
                    let causes = Vec::from_iter(causes).join(", and for others ");
                    let cause = format!("for some rows, {causes}");
                    self.report_trigger(instance, installed, id, (actor, full), cause, true);
                }
                // A retry considers only the events it was kept for, so it
                // does not make up for a query that failed in the first run.
                if let Some(scan) = local.as_mut()
                    && scan.retained.is_none()
                {
                    scan.failed.remove(&id.0);
                }
                if let Some(count) = attempt {
                    *count -= 1;
                }
                let missing = requests
                    .as_ref()
                    .map_or_else(Vec::new, |r| r.take_missing());
                let asked = missing.iter().filter_map(|m| responses.get(&m.response));
                let unsent: BTreeSet<Id> = asked.flatten().copied().collect();
                if let Some(listed) = listed {
                    listed.left = (!left.is_over()).then_some(left.after);
                    let again = rows
                        .iter()
                        .filter(|(_, why)| matches!(why, Failure::Clearance | Failure::Waiting));
                    let taken = Taken {
                        cut,
                        left,
                        again: again.map(|(row, _)| *row).collect(),
                        unsent: unsent.clone(),
                        responses,
                        elapsed,
                    };
                    let rule = (id, listed.list);
                    self.settle_turn(place, rule, (&writer, turn_of), state, taken, &projected)?;
                }
                let settles = settles && missing.is_empty();
                // Nothing is asked for a creator who has lost access.
                if !missing.is_empty() && !runner.stopped {
                    let reader = Reader {
                        actor,
                        peer,
                        consumer: Consumer::Rule(id.0.into()),
                        cause: Some(began),
                    };
                    let (sent, held);
                    (self, sent, held) =
                        self.send_for_rule(&reader, (instance, installed), &missing, settings)?;
                    if sent {
                        self.publish_commit(instance)?;
                        changed = true;
                    }
                    if listed.is_some() {
                        self.wait_for_rate((instance, id, actor), &unsent, held);
                    }
                    retry = retry.into_iter().chain(held).min();
                }
                let relation = RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(id.0),
                };
                let time = self.application.sequencing.event_time(self.core.store())?;
                #[cfg(test)]
                let time = self.application.test_time().map_or(time, |at| at as i64);
                // VIEW-69 charges independent intervals for each trigger
                // class. Refused events consume the same allowance.
                let (allowance, usage) = match allowances.entry(id) {
                    Entry::Occupied(slot) => slot.into_mut(),
                    Entry::Vacant(slot) => {
                        let allowance = Allowance::at(&rule.budget, time);
                        let used = allowance.usage(id, &projected.world, &projected.labels)?;
                        slot.insert((allowance, used))
                    }
                };
                let mut unmarked = Vec::new();
                for event in events {
                    let marker = *event.marker.as_bytes();
                    let mut arg = event.value;
                    let target = EventTarget {
                        instance,
                        handler: rule.handler.0,
                        owning_row: Some(marker),
                    };
                    // A returned candidate remains present even if admission
                    // later prevents it from firing. The events that follow
                    // from a retained one appear after it was sent.
                    if let Some(scan) = local.as_mut()
                        && let Some(retained) = &scan.retained
                    {
                        let key = target.encode();
                        let held = retained.targets.contains(&key);
                        if listed.is_none()
                            && (passes.excludes(marker, held)
                                || !held && retained.failed.contains(&id.0))
                        {
                            continue;
                        }
                        scan.unseen.remove(&key);
                    }
                    if self
                        .reader
                        .borrow_mut()
                        .read(|s| s.get(relation, &marker))?
                        .is_some()
                    {
                        continue;
                    }
                    // RULING-PENDING(IDENT-26) Account for the same floor on
                    // the trigger, the marker and the handler invocation.
                    if let Some(floor) = peer.and_then(|p| p.verified.write_bound()) {
                        let bound = projected.labels.intern(floor)?;
                        arg.label = projected.labels.join_ids(&arg.label, &bound)?;
                    }
                    let shape = projected.labels.resolve(&arg.label)?.clone();
                    unmarked.push((target, marker, event.owner, arg, shape));
                }
                assert!(
                    !is_settled || unmarked.is_empty(),
                    "CF_CHECK_LOADS: {id:?} was settled with an event to send"
                );
                if unmarked.is_empty() {
                    if settles && listed.is_none() && !checking_withdrawal {
                        let rule = (instance, installed);
                        self.settle_rule(rule, id, actor, (cut, Ok(())), &projected)?;
                    }
                    continue;
                }
                let writers = crate::directory::restore::issue_writers(
                    self.core.store().path(),
                    source,
                    cause,
                    (&writer, passes.depth(), !firing::personal(&rule.principal)),
                    unmarked.iter().map(|(target, ..)| *target),
                )?;
                for ((target, marker, row_owner, arg, shape), (pinned, owns)) in
                    unmarked.into_iter().zip(writers)
                {
                    if !owns || firing::personal(&rule.principal) && !pinned.is(&writer) {
                        if let Some(listed) = listed {
                            listed.others.extend(row_owner);
                        }
                        continue;
                    }
                    let depth = pinned.depth.max(1);
                    let place = (instance, id);
                    // A later change in the other space refuses what still waits
                    // to run as a person (VIEW-95).
                    let urgent = remote.is_some() && firing::personal(&rule.principal);
                    if !urgent && round.holds(place) {
                        if let Some(scan) = local.as_mut() {
                            scan.deferred.insert(target.encode());
                        }
                        if let Some(listed) = listed {
                            listed.held.extend(row_owner);
                        }
                        retry = Some(now());
                        continue;
                    }
                    if passes.leaves(depth) {
                        // An event of an earlier pass can still withdraw it.
                        if let Some(scan) = local.as_mut()
                            && let Some(retained) = &scan.retained
                            && let Some(key) = retained.targets.get(&target.encode())
                        {
                            scan.unseen.insert(key.clone());
                        }
                        if let Some(listed) = listed {
                            listed.later.extend(row_owner);
                        }
                        continue;
                    }
                    let used = usage.entry(shape.clone()).or_default();
                    if !allowance.permits(*used) {
                        // The cause owns this key until a later interval or refusal.
                        if let Some(scan) = local.as_mut() {
                            scan.deferred.insert(target.encode());
                        }
                        if let Some(listed) = listed {
                            listed.held.extend(row_owner);
                        }
                        retry = retry.into_iter().chain([allowance.renews_at()]).min();
                        continue;
                    }
                    // A refused commit leaves no marker. A second pass records
                    // the refusal, so the call reads as an error (LANG-136).
                    let start = Instant::now();
                    let mut sent = false;
                    let mut refused = None;
                    let user = did(&actor.0);
                    loop {
                        self = self.with_ingress()?;
                        let first = refused.is_none();
                        let entry = match self.application.reserved()?.admit(
                            actor,
                            target,
                            first.then(|| marker.to_vec()),
                            now() as i64,
                            now() as i64,
                        )? {
                            Some(Admission::New(entry)) => entry,
                            // The server stopped between the two passes.
                            Some(Admission::Redelivery { outcome, .. }) if first => {
                                let Some(reason) = refusal(&EventOutcome::decode(&outcome)?) else {
                                    break;
                                };
                                *used += 1;
                                refused =
                                    Some((reason, Used::unknown().refusal(&shape, user.clone())?));
                                continue;
                            }
                            _ => break,
                        };
                        if first {
                            *used += 1;
                        }
                        let queued = entry.queue(installed.hash.0, vec![], None, time, marker);
                        let reviewed = plan.handlers[&rule.handler]
                            .exported_verb
                            .is_some_and(|verb| settings.reviews(installed.hash, verb));
                        let mut observed = shape.clone();
                        let before = self.application.busy_sources.take();
                        let prepared = if let Some((reason, label)) = &refused {
                            observed = label.clone();
                            Err(*reason)
                        } else if runner.stopped {
                            // Everyone who reads the space may read its member
                            // list, so the error needs no label for that.
                            Err(ReasonClass::Role(Role::Writer))
                        } else if reviewed {
                            Err(ReasonClass::Evidence)
                        } else if depth > HOP_LIMIT {
                            Err(ReasonClass::Budget)
                        } else {
                            let execution = self.execution();
                            let prepared = execution.run(
                                Input::Issue(peer, id, marker, &arg, &projected.labels),
                                installed,
                                instance,
                                rule.handler,
                                &queued,
                                &self.application.effects,
                            );
                            observed = execution.used.refusal(&shape, user.clone())?;
                            prepared
                        };
                        let busy = self.application.busy_sources.replace(before);
                        if let Some(remote) = &mut remote
                            && self.waits(remote, &busy)
                        {
                            self.application.reserved()?.release(&entry);
                            let store = self.core.store();
                            restore::unpin_issue(store.path(), remote.cause, target)?;
                            *used -= 1;
                            if let Some(listed) = listed {
                                listed.held.extend(row_owner);
                            }
                            break;
                        }
                        self.application.busy_sources.get_mut().extend(busy);
                        let mut store = self.core.into_store()?;
                        let class = LabelStore::open(&store)?
                            .write(&mut store, |tx| tx.intern_class_shape(&shape))?;
                        let failure = match &prepared {
                            Ok((_, _, effects)) => {
                                effects.issue_failure.unwrap_or(ReasonClass::Policy)
                            }
                            Err(reason) => *reason,
                        };
                        let mut prepared = prepared.unwrap_or_else(|reason| {
                            (
                                EventOverlay::new(EventOutcome::Refused(RefusalReason::class(
                                    reason,
                                ))),
                                vec![],
                                Effects::default(),
                            )
                        });
                        if !prepared.0.commit_decision.applied() {
                            prepared = (
                                EventOverlay::new(EventOutcome::Accepted(vec![])),
                                vec![],
                                Effects::default(),
                            );
                        }
                        let request = prepared.1.first().map(|r| {
                            idempotency_key(
                                &self.application.identity,
                                queued.ingress,
                                r.site,
                                r.ordinal,
                            )
                        });
                        let outcome = match prepared.2.issue_result.take() {
                            Some((value, result)) => {
                                let shape = shape.join(&result);
                                let class = LabelStore::open(&store)?
                                    .write(&mut store, |tx| tx.intern_class_shape(&shape))?;
                                Outcome::Returned(value, class)
                            }
                            None if agent && request.is_some() => Outcome::Pending,
                            None if runner.stopped => {
                                let class = LabelStore::open(&store)?
                                    .write(&mut store, |tx| tx.intern_class_shape(&observed))?;
                                Outcome::Stopped(class)
                            }
                            None => {
                                let class = LabelStore::open(&store)?
                                    .write(&mut store, |tx| tx.intern_class_shape(&observed))?;
                                Outcome::Failed(failure, class)
                            }
                        };
                        let marker = Marker {
                            id: marker,
                            instance,
                            owner: row_owner.map_or_else(
                                || {
                                    if projected.configured && scope == Scope::PerUser {
                                        actor.0
                                    } else {
                                        owner(instance, actor.0, scope)
                                    }
                                },
                                |id| *id.as_bytes(),
                            ),
                            partition: if scope == Scope::PerSpace {
                                0
                            } else {
                                projected.policy.partition
                            },
                            class,
                            depth,
                            actor: actor.0,
                            time,
                            request,
                            outcome,
                        };
                        prepared
                            .0
                            .upserts
                            .push((relation, marker.row(store.indexes(relation)?)));
                        // The host records a refusal itself, because the
                        // person's session may have ended.
                        let caller = peer.filter(|p| first && !p.detached);
                        if !first {
                            prepared.2.writer = peer.and_then(Peer::provenance);
                        }
                        if !prepared.1.is_empty() {
                            let event = BTreeSet::from([queued.random_seed]);
                            restore::record_causes(&store, &event, began)?;
                        }
                        let report = commit(
                            &mut store,
                            &mut self.application.sequencing,
                            &self.application.effects,
                            Some(plan),
                            queued,
                            prepared,
                            caller.map(|peer| Caller {
                                peer,
                                message: None,
                                generation: self.generation,
                                signed: None,
                                replay: None,
                            }),
                        )?;
                        sent = true;
                        let applied = report.outcomes.iter().any(|(_, o)| o.applied());
                        if applied {
                            crate::directory::restore::materialized_issue(store.path(), target)?;
                        }
                        self.application.pending |= !report.outbox.is_empty();
                        // A refusal counts, because the event of another call
                        // can depend on the error.
                        if !report.changed.is_empty() {
                            passes.fired();
                            changed = true;
                            if let Some(directory) = self.application.directory.upgrade() {
                                let mut chains = directory.chains.lock().unwrap();
                                chains
                                    .entry(self.application.space_id)
                                    .or_default()
                                    .fired(depth);
                            }
                        }
                        let shows = !report.changed.is_empty();
                        let mut store = Self::install_batch(
                            &mut self.engine,
                            &mut self.application,
                            store,
                            &report,
                        )?;
                        self.application.replenish(&mut store)?;
                        self.core = SpaceInstance::open(store, settings.sender_role)?;
                        settings.configure(&mut self.core);
                        if shows {
                            self.publish_commit(instance)?;
                        }
                        if applied || !first {
                            break;
                        }
                        let reason = report.outcomes.iter().find_map(|(_, o)| refusal(o));
                        refused = Some((reason.unwrap_or(ReasonClass::Policy), observed));
                    }
                    round.tried(place, start, sent);
                }
            }
            if !passes.advance() {
                break;
            }
        }
        for (id, listed) in lists {
            let Some(listed) = listed else {
                continue;
            };
            let rule = &plan.rules[&id];
            let handler = rule.handler;
            let Some(Runner { actor, .. }) = runner(&rule.principal, creator, person) else {
                continue;
            };
            let cause = (actor, cause_for(actor));
            let Some((after, at)) = self.end_turn(instance, id, cause, listed) else {
                incomplete.entry(handler).or_insert(0);
                continue;
            };
            retry = retry.into_iter().chain(at).min();
            if let Some(scan) = &mut local {
                // Only the end of a round shows that an event is withdrawn.
                let prefix = EventTarget {
                    instance,
                    handler: handler.0,
                    owning_row: None,
                }
                .encode();
                let waits = scan.unseen.extract_if(.., |key| key.starts_with(&prefix));
                scan.deferred.extend(waits);
                let after = after.map(|id| id.map(|id| *id.as_bytes()));
                scan.unfinished.insert(id.0, after);
            }
        }
        if let Some(scan) = local
            && !scan.unseen.is_empty()
        {
            let complete: Vec<_> = incomplete
                .into_iter()
                .filter(|(_, count)| *count == 0)
                .map(|(handler, _)| {
                    EventTarget {
                        instance,
                        handler: handler.0,
                        owning_row: None,
                    }
                    .encode()
                })
                .collect();
            // A row that failed is released too. The commit that mends it
            // sends its event, as after a failure in the first scan.
            scan.unseen
                .retain(|key| complete.iter().any(|prefix| key.starts_with(prefix)));
        }
        Ok((self, changed, retry))
    }
}

pub(in crate::directory) struct Notice {
    pub(in crate::directory) requester: [u8; 32],
    source: [u8; 32],
    queue: [u8; 32],
    request: [u8; 32],
    status: String,
    ingress: u64,
    batch: u64,
}

fn is_notice(target: EventTarget) -> bool {
    matches!(
        target.handler,
        crate::connectors::NOTICE | crate::connectors::CANCEL_NOTICE
    )
}

/// Finds the verb of a home that takes notices, and gives `texts` the numbers
/// that its arguments have. A home can run another version of the server's
/// pattern, or a pattern of its owner's, so the installed plan and its lock
/// decide. A verb that needs a reviewed press takes no event from the server.
fn notice_event(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    texts: [(&str, String); 4],
) -> Option<(VerbId, HandlerId, BTreeMap<u32, Value>)> {
    let interface = &plan.interface;
    let (&id, verb) = interface
        .verbs
        .iter()
        .find(|(_, verb)| verb.name.current.index_key() == b"announceAgent")?;
    if plan.needs_gesture(verb) {
        return None;
    }
    let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
    let names = lock.verb_fields().remove(&id.0)?;
    let TypeDef::Row { fields } = &plan.types[verb.argument_row_type.0 as usize] else {
        return None;
    };
    let mut texts = BTreeMap::from(texts);
    let mut values = BTreeMap::new();
    for (&FieldId(slot), field) in fields {
        let value = match texts.remove(names.get(slot as usize)?.as_str()) {
            Some(text) if plan.types[field.ty.0 as usize] == TypeDef::String => {
                Value::Text(text.as_str().into())
            }
            None if field.optional => Value::Undefined,
            _ => return None,
        };
        values.insert(slot, value);
    }
    texts.is_empty().then_some((id, verb.handler, values))
}

impl Live {
    pub(super) fn stage_internal(
        &mut self,
        (source, principal): (&QueuedEvent, PrincipalId),
        instance: [u8; 32],
        request: [u8; 32],
        handler: u32,
        overlay: &mut EventOverlay,
    ) -> HostResult<()> {
        let target = EventTarget {
            instance,
            handler,
            owning_row: Some(request),
        };
        let time = source.admitted_at_ms;
        if let Some(Admission::New(next)) = self
            .application
            .reserved()?
            .admit(principal, target, None, time, time)?
        {
            overlay
                .rule_firings
                .push(commonfabric_core_store::sequencer::RuleFiring {
                    source_ingress: source.ingress,
                    rule: handler,
                    ingress: next.ingress(),
                    principal: principal.0,
                    target: target.encode(),
                });
        }
        Ok(())
    }

    /// The durable handoff names only the source row. Read its latest state
    /// on redelivery so a delayed wake cannot revive a completed request. That
    /// state makes the earlier notices of the request superfluous.
    pub(in crate::directory) fn notices(&self) -> HostResult<Vec<Notice>> {
        use crate::directory::system::REQUESTS;
        let relation = crate::connectors::requests();
        let fields = &REQUESTS.compiled.updated_lock.fields[&relation.relation.0].active;
        let mut reader = self.reader.borrow_mut();
        let mut notices = vec![];
        let mut newer = BTreeSet::new();
        for pending in reader.read(pending_internal)?.into_iter().rev() {
            let e = pending.event;
            let target = e.target();
            if !is_notice(target)
                || self
                    .application
                    .effects
                    .harness_target(target.instance)
                    .is_none()
            {
                continue;
            }
            let Some(request) = target.owning_row else {
                continue;
            };
            if !newer.insert((target.instance, request)) {
                continue;
            }
            let batch = pending.causing_batch.ok_or("Missing notice batch")?;
            let notice = |status: String| Notice {
                requester: e.principal().0,
                source: self.core.space_id(),
                queue: target.instance,
                request,
                status,
                ingress: e.ingress(),
                batch,
            };
            // A notice follows its row's insertion, so a missing row was removed.
            let Some(row) = reader.read(|s| s.get(relation, &request))? else {
                notices.push(notice("removed".into()));
                continue;
            };
            if row.owner != target.instance
                || row.fields.get(&fields["requester"])
                    != Some(&Stored::Opaque(
                        Text::from(did(&e.principal().0).as_str())
                            .index_key()
                            .to_vec(),
                    ))
            {
                continue;
            }
            let Some(Stored::Text(state)) = row.fields.get(&fields["status"]) else {
                continue;
            };
            notices.push(notice(
                if target.handler == crate::connectors::CANCEL_NOTICE {
                    "canceled".into()
                } else {
                    String::from_utf8(state.clone())?
                },
            ));
        }
        notices.reverse();
        Ok(notices)
    }

    /// Completes the notice and the earlier ones of its request.
    pub(in crate::directory) fn acknowledge_notice(
        mut self,
        notice: &Notice,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let mut delivered = self.reader.borrow_mut().read(pending_internal)?;
        delivered.retain(|record| {
            let target = record.event.target();
            is_notice(target)
                && target.instance == notice.queue
                && target.owning_row == Some(notice.request)
                && record.event.ingress() <= notice.ingress
        });
        if delivered.is_empty() {
            return Ok(self);
        }
        let mut store = self.core.into_store()?;
        store.write(|w| {
            for record in &delivered {
                let batch = record.causing_batch.unwrap_or(notice.batch);
                let ingress = record.event.ingress();
                let outcome = b"delivered";
                commonfabric_core_store::events::complete_internal(w, ingress, batch, outcome)?;
            }
            Ok(())
        })?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        Ok(self)
    }

    /// EFFECT-64. Sends the notice to the home's pattern. Clears `delivered`
    /// where the notice stays and is sent again.
    pub(in crate::directory) fn announce(
        mut self,
        n: &Notice,
        delivered: &mut bool,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        use crate::auth::{hex, log_error, redacted_space};
        let actor = PrincipalId(n.requester);
        if !self.core.role(actor).is_some_and(Role::is_owner) {
            return Ok(self);
        }
        let Some(root) = self.reader.borrow_mut().read(|s| s.root_instance())? else {
            return Ok(self);
        };
        let installed = match self.delayed(root.id, actor, root.plan)? {
            Delayed::Ready(installed) => installed,
            Delayed::Refused => {
                *delivered = false;
                return Ok(self);
            }
            Delayed::Gone => return Ok(self),
        };
        let texts = [
            ("queue", hex(&n.queue)),
            ("requestId", hex(&n.request)),
            ("space", did(&n.source)),
            ("status", n.status.clone()),
        ];
        let lock = installed.lock.as_deref();
        let event = notice_event(&installed.plan, lock, texts).filter(|(_, handler, _)| {
            !settings.requires_review(installed.hash, &installed.plan, *handler)
        });
        let Some((verb, handler, values)) = event else {
            log_error(
                &format!("No agent notice for {}", redacted_space(&n.requester)),
                "Its home has no verb announceAgent that the server can send one to",
            );
            return Ok(self);
        };
        self = self.prepare_actor(actor, *root.id.as_bytes(), &installed, settings)?;
        let target = EventTarget {
            instance: *root.id.as_bytes(),
            handler: verb.0,
            owning_row: None,
        };
        self = self.with_ingress()?;
        let time = self.application.sequencing.event_time(self.core.store())?;
        let retry = commonfabric_core_ir::bundle::content_hash(
            &[n.source.as_slice(), &n.request, &n.ingress.to_be_bytes()].concat(),
        );
        let entry = match self.application.reserved()?.admit(
            actor,
            target,
            Some(retry.to_vec()),
            now() as i64,
            now() as i64,
        )? {
            Some(Admission::New(entry)) => entry,
            Some(Admission::Redelivery { .. }) => return Ok(self),
            _ => {
                *delivered = false;
                return Ok(self);
            }
        };
        let queued = entry.queue(root.plan.0, vec![], None, time, retry);
        let prepared = self.execution().run(
            Input::Notice(&values),
            &installed,
            target.instance,
            handler,
            &queued,
            &self.application.effects,
        );
        let prepared = prepared.and_then(|value| {
            if value.0.commit_decision.applied() {
                Ok(value)
            } else {
                Err(value.2.issue_failure.unwrap_or(ReasonClass::Policy))
            }
        });
        let prepared = match prepared {
            Ok(value) => value,
            Err(reason) => {
                // The same event is admitted again at the next delivery.
                self.application.reserved()?.release(&entry);
                log_error(
                    &format!("An agent notice waits for {}", redacted_space(&n.requester)),
                    format!("Its home refused it as {}", reason.name()),
                );
                *delivered = false;
                return Ok(self);
            }
        };
        let mut store = self.core.into_store()?;
        let report = commit(
            &mut store,
            &mut self.application.sequencing,
            &self.application.effects,
            Some(&installed.plan),
            queued,
            prepared,
            None,
        )?;
        self.application.pending |= !report.outbox.is_empty();
        let mut store =
            Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
        self.application.replenish(&mut store)?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        if !report.changed.is_empty() {
            self.publish_response(target.instance)?;
        }
        Ok(self)
    }
}

/// Bind a queue update to the issuing site through the durable reservation.
/// A worker supplies neither the target relation nor the response label.
fn marker_row(
    live: &Live,
    plan: &ExecutablePlan,
    request: &commonfabric_core_store::outbox::Request,
) -> Option<(RelationKey, Row, TypeId)> {
    let binding = &request.binding;
    let (&id, _) = plan
        .effects
        .iter()
        .find(|(_, e)| e.receiver.0 == binding.handler)?;
    let RulePrincipal::Writer {
        agent: true,
        output,
        ..
    } = plan.rules.get(&RuleId(id.0))?.principal
    else {
        return None;
    };
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(id.0),
    };
    let mut reader = live.reader.borrow_mut();
    let row = reader
        .read(|s| s.get(relation, &binding.owning_row.unwrap_or_default()))
        .ok()??;
    (binding.owning_row == Some(row.id)
        && row.fields.get(&0) == Some(&Stored::Bytes(binding.instance.to_vec()))
        && row.fields.get(&5) == Some(&Stored::Bytes(request.request_id.to_vec()))
        && row.fields.get(&8) == Some(&Stored::Int(0)))
    .then_some((relation, row, output))
}

impl Live {
    /// Records what a verb of a request queue did for its request: progress
    /// in the row that made the request, and a notice to the worker.
    pub(super) fn stage_notice(
        &mut self,
        source: &QueuedEvent,
        target: EventTarget,
        id: [u8; 32],
        overlay: &mut EventOverlay,
        effects: &mut Effects,
    ) -> HostResult<Option<[u8; 32]>> {
        use crate::directory::system::REQUESTS;
        if !overlay.commit_decision.applied() {
            return Ok(None);
        }
        let is = |name| target.handler == REQUESTS.verb(name);
        let marked = if is("claim") || is("reportProgress") || is("recordProgress") {
            self.progress_marker(id, overlay, effects)?
        } else {
            None
        };
        if is("claim") || is("recordResult") || crate::connectors::ends_request(target.handler) {
            self.stage_internal(
                (source, PrincipalId(source.principal)),
                target.instance,
                id,
                crate::connectors::NOTICE,
                overlay,
            )?;
        }
        Ok(marked)
    }

    fn progress_marker(
        &self,
        id: [u8; 32],
        overlay: &EventOverlay,
        effects: &mut Effects,
    ) -> HostResult<Option<[u8; 32]>> {
        use crate::directory::system::REQUESTS;
        let Some(request) = commonfabric_core_store::outbox::Outbox::lookup(self.core.store(), id)?
        else {
            return Ok(None);
        };
        if request.binding.owning_row.is_none() {
            return Ok(None);
        }
        let origin = request.binding.instance;
        let key = commonfabric_core_ir::identity::Id::from_bytes(origin);
        let Some(source) = self.reader.borrow_mut().read(|s| s.instance(key))? else {
            return Ok(None);
        };
        let Some(installed) = self.installation(key, request.principal, source.plan)? else {
            return Ok(None);
        };
        let Some((relation, mut row, _)) = marker_row(self, &installed.plan, &request) else {
            return Ok(None);
        };
        let queue = crate::connectors::requests();
        let Some((_, update)) = overlay
            .upserts
            .iter()
            .find(|(r, v)| *r == queue && v.id == id)
        else {
            return Ok(None);
        };
        let milestone =
            REQUESTS.compiled.updated_lock.fields[&queue.relation.0].active["milestone"];
        let Some(Stored::Record(out)) = row.fields.get_mut(&11) else {
            return Ok(None);
        };
        if let Some(v) = update.fields.get(&milestone) {
            out.insert(2, v.clone());
        } else {
            out.remove(&2);
        }
        // RULING-PENDING(IDENT-26) Progress and result use the response bound.
        let label = update
            .field_labels
            .get(&milestone)
            .ok_or("Missing milestone label")?;
        row.field_labels.insert(11, *label);
        effects.progress = Some((relation, row));
        Ok(Some(origin))
    }
}

impl Response {
    pub(super) fn finish_agent(
        &self,
        live: &Live,
        installed: &InstancePlan,
        lost: bool,
    ) -> Result<Prepared, ReasonClass> {
        let plan = &installed.plan;
        let (relation, mut row, output) =
            marker_row(live, plan, &self.request).ok_or(ReasonClass::Policy)?;
        let task = crate::connectors::AgentPayload::decode(&self.request.payload_bytes)
            .ok_or(ReasonClass::Invalid)?;
        let source = task
            .unbounded
            .then(|| {
                live.reader
                    .borrow_mut()
                    .read(|s| s.get(crate::connectors::requests(), &self.request.request_id))
            })
            .transpose()
            .map_err(|_| ReasonClass::Invalid)?
            .flatten();
        let bytes = match &self.result.response {
            // An unbounded result takes its label from the request's row.
            OutboxResponse::Ok(bytes) if !lost && (!task.unbounded || source.is_some()) => {
                Some(bytes.as_slice())
            }
            _ => None,
        };
        firing::answer(plan, output, &task.schema, bytes, &mut row)?;
        let mut effects = Effects::default();
        let mut class = self.result.label;
        if task.unbounded {
            use crate::directory::system::REQUESTS;
            let queue = crate::connectors::requests();
            let field = REQUESTS.compiled.updated_lock.fields[&queue.relation.0].active["result"];
            if let Some(request) = source {
                let labels =
                    LabelStore::open(live.core.store()).map_err(|_| ReasonClass::Policy)?;
                let actual = *request
                    .field_labels
                    .get(&field)
                    .ok_or(ReasonClass::Policy)?;
                let base = labels.class_shape(class).ok_or(ReasonClass::Policy)?;
                let output = labels.class_shape(actual).ok_or(ReasonClass::Policy)?;
                let prior = labels
                    .class_shape(*row.field_labels.get(&11).ok_or(ReasonClass::Policy)?)
                    .ok_or(ReasonClass::Policy)?;
                let shape = base.join(output).join(prior);
                class = if let Some(id) = labels.find_class(&shape) {
                    id
                } else {
                    let id = labels.next_class(0).map_err(|_| ReasonClass::Policy)?;
                    effects.staged_labels.push(shape);
                    id
                };
            }
        }
        row.field_labels.insert(11, class);
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((relation, row));
        Ok((overlay, vec![], effects))
    }
}

/// EFFECT-64. A home takes a notice under the numbers of its own version, or
/// not at all.
#[cfg(test)]
#[test]
fn a_notice_fits_the_verb_of_the_installed_home() {
    use crate::directory::system::{HOME_ROOT, Pattern};
    let home = |edits: &[(&str, &str)]| {
        let mut modules = HOME_ROOT.request.modules.clone();
        for (from, to) in edits {
            let mut texts = modules.values_mut();
            let text = texts.find(|text| text.contains(from)).expect(from);
            *text = text.replace(from, to);
        }
        let modules = modules.iter().map(|(name, text)| (&**name, &**text));
        let lineage = HOME_ROOT.plan.header.lineage.0;
        Pattern::compile(
            &modules.collect::<Vec<_>>(),
            Some(lineage),
            Default::default(),
        )
    };
    let event = |home: &Pattern, stored: bool| {
        let texts = [
            ("queue", "q".into()),
            ("requestId", "r".into()),
            ("space", "s".into()),
            ("status", "t".into()),
        ];
        let lock = home.compiled.updated_lock.to_json().unwrap().into_bytes();
        let (id, handler, values) =
            notice_event(&home.plan, stored.then_some(lock.as_slice()), texts)?;
        assert_eq!(home.plan.interface.verbs[&id].handler, handler);
        Some(values.into_values().collect::<Vec<_>>())
    };
    let text = |text: &str| Value::Text(text.into());
    let given = ["q", "r", "s", "t"].map(text);
    assert_eq!(event(&HOME_ROOT, true).unwrap(), given);
    assert_eq!(event(&HOME_ROOT, false), None);
    let arguments = "{ requestId: string; space: string; queue: string; status: string }";
    let with = |changed: &str| home(&[(arguments, changed)]);
    let longer = with(&arguments.replace("{ ", "{ about?: string; "));
    let mut later = given.to_vec();
    later.insert(0, Value::Undefined);
    assert_eq!(event(&longer, true).unwrap(), later);
    for other in [
        with(&arguments.replace("{ ", "{ about: string; ")),
        with(&arguments.replace(
            "status: string",
            "status: \"pending\" | \"claimed\" | \"completed\" | \"canceled\" | \"removed\"",
        )),
    ] {
        assert_eq!(event(&other, true), None);
    }
    let without = home(&[("    announceAgent: announceAgent(state),\n", "")]);
    assert_eq!(event(&without, true), None);
    let mut reviewed = home(&[]);
    let mut verbs = reviewed.plan.interface.verbs.values();
    let verb = verbs.find(|v| v.name.current.index_key() == b"announceAgent");
    let handler = verb.unwrap().handler;
    reviewed.plan.interface.reviewed_writers.insert(handler);
    assert_eq!(event(&reviewed, true), None);
}

/// EFFECT-64, PLAN-87. A notice is private to the requester, and so is the fact
/// that there is one. A list that other people may read takes neither, and the
/// notice waits.
#[cfg(test)]
#[tokio::test]
async fn a_notice_waits_where_other_people_may_read_its_list() -> HostResult<()> {
    use crate::directory::{Directory, routing::tests::connect, system::Pattern};
    use commonfabric_core_identity::SigningKey;
    let key = SigningKey::from_seed(&[1; 32]);
    let host = crate::lifecycle::Deployment::new(key, Default::default())?;
    let (_lease, peer, _out) = connect(&host);
    let policy = CreationPolicy {
        default: Some(3),
        ..Default::default()
    };
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(dir.path(), policy)?;
    let shared = &directory.shared;
    let public = "MaxConfidentiality<Default<{id:string}[],[]>,readonly []>";
    for (seed, ty, value, taken) in [
        (
            3,
            "Private<Default<{id:string}[],[]>>",
            "notice.requestId",
            true,
        ),
        (4, public, "notice.requestId", false),
        (5, public, r#""one""#, false),
    ] {
        let code = r#"
import {pattern,handler,type Confidential,type CurrentPrincipal,type Default,type MaxConfidentiality,type PatternState} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
interface State {asked:LIST}
const announceAgent = handler<{requestId:string;space:string;queue:string;status:string},State>((notice,s)=>{
    s.asked.push({id:VALUE});
});
export const Home = pattern((s:PatternState<State>)=>({
    announceAgent:announceAgent(s),asked:s.asked.map((row)=>({id:row.id}))
}));
"#
        .replace("LIST", ty)
        .replace("VALUE", value);
        let pattern =
            Pattern::compile(&[("main.tsx", &code)], Some([seed; 32]), Default::default());
        let lineage = pattern.plan.header.lineage;
        let key = SigningKey::from_seed(&[seed; 32]);
        let id = key.did().digest();
        let mut genesis = commonfabric_core_abi::space::Genesis {
            space_id: id,
            first_owner: peer.session.principal.0,
            root: Some(lineage),
            created_at_ms: 0,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).unwrap();
        directory.create(peer.session.principal, &genesis)?;
        let mut turn = shared.turn(id).await?;
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let compiled = pattern.compiled.clone().into();
        live.save_system(peer.session, lineage, pattern.request.clone(), compiled)?;
        let operation = Some((&[33; 32][..], live.position + 1));
        let inputs = Default::default();
        live.core
            .instantiate_event(
                peer.session,
                lineage,
                &inputs,
                true,
                now() as i64,
                operation,
            )
            .unwrap();
        drop(turn);
        directory.park_idle(std::time::Duration::ZERO)?;

        let notice = Notice {
            requester: peer.session.principal.0,
            source: [5; 32],
            queue: [6; 32],
            request: [7; 32],
            status: "pending".into(),
            ingress: 1,
            batch: 1,
        };
        let mut turn = shared.turn(id).await?;
        turn.slot.wake(shared, id)?;
        // The second attempt gives the same answer and adds nothing.
        for _ in 0..2 {
            let mut delivered = true;
            turn.slot
                .update(|live| live.announce(&notice, &mut delivered, &shared.policy))?;
            assert_eq!(delivered, taken, "{ty} {value}");
        }
        let mut fields = pattern.compiled.updated_lock.fields.iter();
        let (&list, _) = fields.find(|(_, f)| f.active.contains_key("id")).unwrap();
        let rows = RelationKey {
            lineage,
            relation: RelationId(list),
        };
        let store = turn.slot.live.as_ref().unwrap().core.store();
        assert_eq!(store.read(|s| s.scan_relation(rows))?.len(), taken as usize);
    }
    Ok(())
}
