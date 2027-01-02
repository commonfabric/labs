//! Evaluates the trigger queries of `once` and `agent` calls, each as the
//! principal that its events run as. Marker rows and handler writes share the
//! sequencer transaction.
use super::super::demand::Reader;
use super::*;
use crate::{
    directory::{
        application::Creator,
        catalog::{PendingRule, RuleCut},
        restore::{self, DeferredScan, HeldCall, Holder},
        routing::{HeldBy, RuleWriter, press_id},
    },
    exec_core::reads_call,
    lifecycle::chain::{SessionLimits, names_limits},
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    demand::Consumer,
    firing::{self, Allowance, HOP_LIMIT, Marker, Outcome, Passes, Used},
    issues::{self, Failure, RowSteps, Sent, Turn},
    outbox::idempotency_key,
    requests::row_embeddings,
};
use commonfabric_core_kernel::{FactoredLabel, LabelDictionary, LedBy};
use commonfabric_core_store::schema::Value as Stored;
use commonfabric_core_verify::VerifiedPlan;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque, btree_map::Entry},
    sync::Arc,
    time::Instant,
};

mod readers;
mod round;
mod settled;
mod sources;
pub(in crate::directory::application) use readers::CallReads;
use readers::{Fired, Scan};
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
    /// The depths of the next events for changes that a call may read.
    inputs: BTreeMap<[u8; 32], u32>,
    /// A change in another instance wakes only calls in the space scope.
    reader: bool,
    batch: u64,
    /// Whose commit asked for the scan, with the presses that began its chain.
    writer: RuleWriter,
    /// The rules that failed in the scan which this one continues.
    retained: Option<BTreeSet<u32>>,
    /// The events of the commit that an earlier scan has left.
    held: BTreeSet<Vec<u8>>,
    /// Those of `held` that no rule has found again.
    unseen: BTreeSet<Vec<u8>>,
    deferred: BTreeSet<Vec<u8>>,
    failed: BTreeSet<u32>,
    /// Continuations of the previous scan and of this one.
    resumed: restore::Unfinished,
    unfinished: restore::Unfinished,
    /// The rule firings that the scan follows (VIEW-70).
    depth: u32,
    /// See [`DeferredScan::again`].
    again: bool,
    /// See [`DeferredScan::homes`].
    homes: BTreeSet<SpaceId>,
    /// See [`DeferredScan::due`].
    due: Option<u64>,
}

impl LocalScan {
    /// Keeps the events of a rule until its trigger query can read `homes`.
    fn wait_for(&mut self, homes: &BTreeMap<SpaceId, u64>, instance: [u8; 32], handler: HandlerId) {
        self.homes.extend(homes.keys());
        if self.retained.is_none() {
            self.again = true;
            return;
        }
        let handler = EventTarget {
            instance,
            handler: handler.0,
            owning_row: None,
        };
        let handler = handler.encode();
        let own = |key: &&Vec<u8>| key.starts_with(&handler);
        self.deferred.extend(self.held.iter().filter(own).cloned());
    }

    /// Whether the commit has events that only its own scan can send.
    fn owes(&self) -> bool {
        self.due.is_some()
            || !self.unfinished.is_empty()
            || !self.deferred.is_empty()
            || !self.held.is_empty()
    }
}

/// A call whose event is refused, with the plan and the relation of its value.
struct RefusedCall {
    installed: InstancePlan,
    relation: RelationKey,
    marker: [u8; 32],
    call: HeldCall,
}

/// What the instance of a call says when its event is refused.
enum Record {
    Found(Box<RefusedCall>),
    /// The instance has no such call any more.
    Gone,
    /// This build refuses the plan of the instance.
    Unloaded,
}

/// What the refusals of events that waited changed.
#[derive(Default)]
struct Refusals {
    /// The instances with a call that reads as an error now.
    instances: BTreeSet<[u8; 32]>,
    /// The greatest depth of these events (VIEW-70).
    depth: u32,
    /// The events over the allowance of their rule, and when it renews.
    waiting: BTreeSet<Vec<u8>>,
    deadline: Option<u64>,
    /// The instances with a call that keeps its event, because this build refuses
    /// their plan (LIFE-98).
    unloaded: BTreeSet<[u8; 32]>,
}

impl Refusals {
    fn add(&mut self, instance: [u8; 32], depth: u32) {
        self.instances.insert(instance);
        self.depth = self.depth.max(depth);
    }
}

/// A rule that takes the rows of `list` one at a time, during one evaluation.
struct Listed {
    list: RelationId,
    begun: bool,
    /// The rows with an event over its allowance.
    held: BTreeSet<Id>,
    /// The rows with an event that a later pass sends.
    later: BTreeSet<Id>,
    /// The rows whose event waits for another cause, including a grant to the
    /// creator. Every evaluation takes them until one can send the event.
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

impl Runner<'_> {
    fn reader(&self) -> HostResult<PrincipalId> {
        self.peer
            .map_or(Ok(self.actor), |p| p.verified.rule_reader())
    }
}

/// The person whose act caused an evaluation, with their session.
type Person<'a> = (PrincipalId, Option<&'a Peer>);

/// Chooses who runs a rule, or none where that person cannot run it now. There
/// is no `person` where the one who caused the evaluation may not read.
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
fn refusal(outcome: &EventOutcome) -> Option<call::Reason> {
    match outcome {
        o if o.applied() => None,
        EventOutcome::Refused(reason) => match reason.clone().disposition() {
            Disposition::Refused { reason } => Some(reason),
            _ => Some(call::Reason::unavailable()),
        },
        _ => Some(call::Reason::unavailable()),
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
        if self.window.plan.rules.is_empty() {
            return None;
        }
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
/// The handlers that a target names for the scan of a batch.
pub(in crate::directory) const ISSUE_SCANS: [u32; 2] = [ISSUE_SCAN, RESTRICTED_SCAN];

/// The instances of other spaces whose rows a space keeps for its calls. What a
/// further one exports is loaded at each evaluation.
const KEPT: usize = 1024;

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
        let mut staged = false;
        for (instance, plan) in effects.created() {
            staged |= self.stage_issue_scan(source, person, instance, plan, overlay)?;
        }
        Ok(staged)
    }

    /// A text edit runs on the queue that owns the editor's version. It owes
    /// the same scan as a directory write, under the same session limits.
    pub(in crate::directory) fn edit_scan(
        &mut self,
        peer: &Peer,
        instance: [u8; 32],
    ) -> HostResult<Option<u32>> {
        let Some(installed) = self.instance_plan(peer, instance, None) else {
            return Ok(None);
        };
        self.scan_handler(
            (peer.session.principal, Some(peer)),
            instance,
            &installed.plan,
        )
    }

    fn scan_handler(
        &mut self,
        (person, peer): Person<'_>,
        instance: [u8; 32],
        plan: &ExecutablePlan,
    ) -> HostResult<Option<u32>> {
        if !plan
            .rules
            .values()
            .any(|r| matches!(r.principal, RulePrincipal::Writer { .. }))
            && !self.embedding_keys_enabled(plan)
            && self.readers(instance)?.is_empty()
        {
            return Ok(None);
        }
        // The answer to a request that nobody waits for lends no authority.
        let answer = self.application.response_writer.as_ref();
        let limited = answer.is_some_and(|writer| peer.is_none() && writer.session.is_some());
        Ok(Some(
            if limited || RuleWriter::new(person, peer).session.is_some() {
                RESTRICTED_SCAN
            } else {
                ISSUE_SCAN
            },
        ))
    }

    fn stage_issue_scan(
        &mut self,
        source: &QueuedEvent,
        (person, peer): Person<'_>,
        instance: [u8; 32],
        (plan, hash): (&ExecutablePlan, PlanHash),
        overlay: &mut EventOverlay,
    ) -> HostResult<bool> {
        if !overlay.commit_decision.applied() {
            return Ok(false);
        }
        // The answer to a request that nobody waits for lends no authority.
        let answer = self.application.response_writer.as_ref();
        let own = peer.map(|peer| RuleWriter::new(person, Some(peer)));
        let writer = own.as_ref().or(answer);
        let limits = writer.and_then(|writer| writer.limits.clone());
        let Some(handler) = self.scan_handler((person, peer), instance, plan)? else {
            return Ok(false);
        };
        let scan = self.stage_internal((source, person), instance, hash.0, handler, overlay)?;
        self.application
            .sequencing
            .scan_limits
            .extend(scan.zip(limits));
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
            if let Some(scan) = self.deferred_scan(ingress)?
                && !scan.follow.as_ref().is_some_and(|f| f.immediate)
            {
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
        #[cfg(test)]
        if self.application.leaves_rules {
            return Ok((self, false));
        }
        let pending = self.reader.borrow_mut().read(pending_internal)?;
        let scans: Vec<_> = pending
            .iter()
            .map(|entry| (entry.event.ingress(), entry.event.target()))
            .collect();
        let mut pending = VecDeque::from(pending);
        pending.retain(|entry| retry.is_none_or(|id| id == entry.event.ingress()));
        let mut changed = false;
        let mut inspected = BTreeSet::new();
        while let Some(entry) = self.next_scan(&mut pending, &inspected) {
            let event = entry.event;
            let target = event.target();
            if !matches!(target.handler, ISSUE_SCAN | RESTRICTED_SCAN) {
                continue;
            }
            let ingress = event.ingress();
            if retry.is_none() && self.application.issue_deadlines.contains_key(&ingress) {
                continue;
            }
            let queued = self.deferred_scan(ingress)?;
            let mut follow = queued.as_ref().and_then(|scan| scan.follow.clone());
            let immediate = follow.as_ref().is_some_and(|f| f.immediate);
            let origin = queued.as_ref().map(|scan| scan.writer.clone());
            let kept = queued.filter(|_| !immediate);
            if let Some(follow) = &mut follow {
                follow.immediate = false;
            }
            if let Some(scan) = &kept
                && retry.is_none()
            {
                self.application
                    .issue_deadlines
                    .insert(ingress, scan.deadline);
                continue;
            }
            let mut held = BTreeSet::new();
            let actor = event.principal();
            let batch = entry.causing_batch.ok_or("Missing issue source")?;
            if kept.is_some() || self.core.store().holds_issues(batch)? {
                // The server can stop before a retry has stored the events that
                // it left. What the commit has pinned and not sent is held too.
                let pinned = restore::pinned_issues(self.core.store().path(), batch)?;
                let own = |key: &Vec<u8>| key.starts_with(&target.instance);
                held.extend(pinned.into_iter().filter(own));
            }
            if let Some(scan) = &kept {
                held.extend(scan.targets.iter().cloned());
            }
            let peer = peer.filter(|p| p.session.principal == actor && p.active());
            // The session can have ended. Its limits still hold for what it caused.
            // An earlier server did not store them, and then nothing runs.
            let limits = match target.handler {
                RESTRICTED_SCAN => self.core.store().scan_limits(ingress)?,
                _ => None,
            };
            let limits = limits.and_then(|(name, bytes)| SessionLimits::read(name, bytes));
            let limited;
            let open = peer.filter(|p| !p.keeps_limits());
            let peer = match &limits {
                Some(limits) if RuleWriter::new(actor, open).session == Some(limits.name) => open,
                Some(limits) => {
                    limited = Peer::limited(limits, self.directory().as_deref())?;
                    Some(&*limited)
                }
                None if target.handler == RESTRICTED_SCAN => None,
                // Such a scan has no limits, so those of the caller do not apply.
                None => peer.filter(|p| p.verified.limits().is_none()),
            };
            let writer = RuleWriter::new(actor, peer);
            // A retry keeps the limits of the session that caused the scan.
            let cause = origin.map(|writer| RuleWriter {
                limits: limits.clone(),
                ..writer
            });
            let ended = target.handler == RESTRICTED_SCAN && writer.session.is_none();
            // Other scans go on from what their events record.
            let whole = kept.as_ref().filter(|scan| scan.again);
            let reader = follow.as_ref().is_some_and(|f| !f.changed);
            let original = kept.is_none() && !reader;
            // A fresh scan continues the request of the acting session.
            // A retry or a follow keeps the depth of its original cause.
            let hops = cause.as_ref().unwrap_or(&writer).hops;
            let depth = follow.as_ref().map_or(hops, |f| f.depth.saturating_sub(1));
            let depth = whole.map_or(depth, |scan| scan.depth.max(depth));
            let kept_until = kept.as_ref().map_or_else(now, |scan| scan.deadline);
            let (retained, resumed) = match kept {
                Some(scan) if !scan.again => (Some(scan.failed), scan.unfinished),
                _ => (None, Default::default()),
            };
            let mut scan = LocalScan {
                inputs: follow
                    .as_ref()
                    .map(|f| f.inputs.clone())
                    .unwrap_or_default(),
                reader,
                batch,
                writer: cause.clone().unwrap_or_else(|| match ended {
                    true => RuleWriter::ended(actor),
                    false => writer.clone(),
                }),
                unseen: held.clone(),
                failed: retained.clone().unwrap_or_default(),
                held,
                retained,
                deferred: Default::default(),
                depth,
                again: false,
                homes: Default::default(),
                due: None,
                resumed,
                unfinished: Default::default(),
            };
            scan.writer.presses = match &follow {
                Some(follow) => follow.presses.clone(),
                None => self
                    .core
                    .store()
                    .chain_presses(batch)?
                    .into_iter()
                    .map(|ingress| press_id(self.core.space_id(), ingress))
                    .collect(),
            };
            let hash = PlanHash(target.owning_row.ok_or("Missing issue plan")?);
            let key = commonfabric_core_ir::identity::Id::from_bytes(target.instance);
            let installed = match self.installed_plan(key, hash)? {
                Delayed::Ready(installed) => Some(installed),
                Delayed::Refused => continue,
                Delayed::Gone => None,
            };
            let readable = self.reads_instance(key, actor)?;
            let same = cause.as_ref().is_none_or(|cause| *cause == writer);
            if readable
                && same
                && installed
                    .as_ref()
                    .is_some_and(|i| runs(&i.plan, true, |_| true))
                && peer.is_some_and(|p| p.awaits_access(&self))
            {
                // The stored scan stays as it is. The events of the instance's
                // creator do not depend on the session (VIEW-90).
                let mut own = LocalScan {
                    retained: None,
                    unseen: Default::default(),
                    failed: Default::default(),
                    ..scan
                };
                let mut renews = None;
                if let Some(installed) = &installed
                    && runs(&installed.plan, false, |_| true)
                {
                    let fired;
                    let mut round = Round::new(&self.application, retry.is_none());
                    (self, fired, renews) = self.evaluate_issues(
                        (own.writer.began(), None),
                        (target.instance, installed),
                        None,
                        (Some(&mut own), None),
                        &mut round,
                        settings,
                    )?;
                    renews = renews.map(|at| at.max(round.next()));
                    if fired.any() {
                        changed = true;
                        self.publish_for(&own.writer, [target.instance])?;
                        let source = Scan {
                            request: follow.as_ref().and_then(|f| f.request),
                            writer: own.writer.clone(),
                            personal: follow.as_ref().is_none_or(|f| f.personal),
                            handler: target.handler,
                            batch,
                        };
                        self = self.follow(&source, depth + 1, &fired, &mut pending)?;
                    }
                }
                // The deadline names this wait. A space that parks meanwhile comes
                // back with the stored one, or evaluates the scan when it opens.
                let at = kept_until;
                self.application.issue_deadlines.insert(ingress, at);
                if let Some((directory, limits)) = self.directory().zip(limits) {
                    let scan = (self.core.space_id(), ingress, at);
                    directory.await_word(scan, limits, renews);
                }
                continue;
            }
            if target.handler == RESTRICTED_SCAN
                && let Some(directory) = self.directory()
            {
                directory.end_wait(self.core.space_id(), ingress);
            }
            // The events of a person need that person's access. The other
            // events of the instance run as its creator.
            let at = now();
            #[cfg(test)]
            let at = self.application.issue_time.unwrap_or(at);
            let admitted = readable
                && same
                && follow.as_ref().is_none_or(|f| f.personal)
                && (target.handler == ISSUE_SCAN
                    || peer.is_some_and(|p| {
                        p.access(&self).is_some_and(Role::can_read) && p.verified.live(at).is_ok()
                    }))
                && self.core.role(actor).is_some_and(Role::can_read);
            // Loading another instance's exports needs a session. Only an
            // unrestricted scan can be admitted without one (VIEW-90).
            let detached;
            let peer = if admitted && peer.is_none() {
                detached = Peer::detached(actor)?;
                Some(&*detached)
            } else {
                peer
            };
            // A handler can change itself and another instance in the
            // same batch. Order their first scans as well as later ones.
            if pending.iter().any(|other| {
                other.causing_batch == Some(batch)
                    && other.event.target().handler == target.handler
                    && other.event.principal() == actor
            }) && self.unknown_reads(target.instance)
                && inspected.insert(ingress)
                && let Some(installed) = &installed
            {
                let person = admitted.then_some((actor, peer));
                self = self.discover_reads(
                    (person, scan.writer.actor, scan.writer.began() == NOBODY),
                    target.instance,
                    installed,
                    settings,
                )?;
                pending.push_front(commonfabric_core_store::events::PendingInternal {
                    event,
                    causing_batch: Some(batch),
                });
                continue;
            }
            // Losing access ends the person's events, including held calls.
            let mut denied = !admitted && self.core.role(actor).is_none_or(Role::can_read);
            let mut deadline = None;
            let mut waiting = BTreeSet::new();
            let mut refused = Fired::default();
            if !admitted && !scan.held.is_empty() {
                let path = self.core.store().path();
                let calls = restore::held_calls(path, &scan.held)?;
                // If the server stops between a refusal and the evaluation below,
                // the calls of the creator still have to read the error.
                if !calls.is_empty() {
                    let pins = restore::issue_pins(path, &calls)?;
                    let depths = pins.iter().flatten().map(|pin| pin.depth.max(1));
                    let interrupted = DeferredScan {
                        follow: follow.clone(),
                        writer: scan.writer.clone(),
                        deadline: kept_until,
                        targets: scan.held.clone(),
                        failed: scan.failed.clone(),
                        again: true,
                        homes: Default::default(),
                        due: None,
                        depth: depths.max().unwrap_or(0).max(scan.depth),
                        unfinished: Default::default(),
                    };
                    restore::defer_scan(path, ingress, &interrupted)?;
                }
                let refusals;
                (self, refusals) =
                    self.refuse_issues(&scan.writer, None, calls, |_| false, settings)?;
                // The scan waits for a plan that this build accepts.
                if !refusals.unloaded.is_empty() {
                    continue;
                }
                deadline = refusals.deadline;
                waiting = refusals.waiting;
                if !refusals.instances.is_empty() {
                    changed = true;
                    denied = true;
                    self.publish_for(&scan.writer, refusals.instances.iter().copied())?;
                    for instance in refusals.instances {
                        refused.evaluated(instance, refusals.depth);
                    }
                    // The calls of the creator can read the errors, so they are
                    // evaluated as after a commit.
                    scan.retained = None;
                    scan.held.clear();
                    scan.unseen.clear();
                    scan.failed.clear();
                    scan.depth = scan.depth.max(refusals.depth);
                }
            }
            let mut outcome = match &installed {
                Some(_) if !denied => "delivered",
                _ => "refused",
            };
            let mut fired = Fired::default();
            if let Some(installed) = installed
                && (admitted || runs(&installed.plan, false, |_| true))
            {
                let deferred;
                let mut round = Round::new(&self.application, retry.is_none());
                (self, fired, deferred) = self.evaluate_issues(
                    (scan.writer.began(), admitted.then_some((actor, peer))),
                    (target.instance, &installed),
                    None,
                    (Some(&mut scan), None),
                    &mut round,
                    settings,
                )?;
                changed |= fired.any();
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
                // Another scan can do the rest of this one, but not its refusals.
                let repeats =
                    !scan.owes() && self.scan_repeats(&scans, ingress, target, &scan.writer)?;
                let deferred = deferred.map(|at| at.max(round.next()));
                scan.due = scan.due.into_iter().chain(deadline).min();
                deadline = deadline
                    .into_iter()
                    .chain(deferred.filter(|_| !repeats))
                    .min();
            }
            if let Some(deadline) = deadline {
                scan.deferred.append(&mut waiting);
                restore::defer_scan(
                    self.core.store().path(),
                    ingress,
                    &DeferredScan {
                        follow: follow.clone(),
                        writer: scan.writer.clone(),
                        deadline,
                        targets: scan.deferred,
                        failed: scan.failed,
                        again: scan.again,
                        homes: scan.homes,
                        due: scan.due,
                        depth: scan.depth,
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
            if fired.any() {
                if self.application.unpublished.is_some() {
                    self.publish_due()?;
                } else {
                    self.publish_for(&scan.writer, [target.instance])?;
                }
            }
            fired.merge(refused);
            if original {
                fired.evaluated(target.instance, depth);
            }
            let source = Scan {
                request: follow.as_ref().and_then(|f| f.request),
                writer: scan.writer.clone(),
                personal: follow.as_ref().is_none_or(|f| f.personal),
                handler: target.handler,
                batch,
            };
            self = self.follow(&source, depth + 1, &fired, &mut pending)?;
            // What this act did not send, a later one can. Only a call whose rule
            // failed keeps its pin.
            if self.core.store().holds_issues(batch)? {
                let path = self.core.store().path();
                if !admitted || deadline.is_none() {
                    restore::leave_issues(path, batch, target.instance)?;
                }
                if deadline.is_none() {
                    let holder = Holder::Batch(batch, target.instance);
                    restore::release_issues(path, holder)?;
                }
            }
            if deadline.is_some() {
                continue;
            }
            self.abandon_turns(Some(target.instance), Cause::Commit(batch));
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

    /// The time that decides whose allowance an event uses which is sent or
    /// refused now.
    fn issue_time(&mut self) -> HostResult<i64> {
        let time = self.application.sequencing.event_time(self.core.store())?;
        #[cfg(test)]
        let time = self.application.test_time().map_or(time, |at| at as i64);
        Ok(time)
    }

    /// Publishes what rules changed in `instances` for an act of `writer`. This
    /// can evaluate rules in other spaces, also after the session has ended.
    fn publish_for(
        &mut self,
        writer: &RuleWriter,
        instances: impl IntoIterator<Item = [u8; 32]>,
    ) -> HostResult<()> {
        let writer = Some(writer.clone());
        let outer = std::mem::replace(&mut self.application.response_writer, writer);
        for instance in instances {
            self.publish_response(instance)?;
        }
        self.application.response_writer = outer;
        Ok(())
    }

    /// When to look again at a scan whose rules wait for Homes, if it has
    /// nothing to do now, because none of them can be read yet.
    pub(in crate::directory) fn scan_waits(&self, ingress: u64) -> HostResult<Option<u64>> {
        let (Some(directory), Some(scan)) = (
            self.application.directory.upgrade(),
            self.deferred_scan(ingress)?,
        ) else {
            return Ok(None);
        };
        if scan.due.is_some_and(|due| due <= now()) {
            return Ok(None);
        }
        let mut next = scan.due;
        for home in &scan.homes {
            let Some(wait) = directory.home_wait(*home) else {
                return Ok(None);
            };
            next = next.into_iter().chain([now() + u64::from(wait)]).min();
        }
        Ok(next.filter(|_| !scan.homes.is_empty()))
    }

    /// Whether another scan of the same instance for the same writer waits for
    /// a Home and then runs as a whole. It finds all that this one would, so
    /// many commits do not leave many scans.
    fn scan_repeats(
        &self,
        scans: &[(u64, EventTarget)],
        ingress: u64,
        target: EventTarget,
        writer: &RuleWriter,
    ) -> HostResult<bool> {
        for &(other, place) in scans {
            if other != ingress
                && place == target
                && let Some(scan) = self.deferred_scan(other)?
                && scan.again
                && scan.follow.is_none()
                && scan.writer == *writer
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the rules of `cause` also run for a later change, which finds
    /// the same events. The creator's events that `cause` holds pass to it.
    fn superseded(&self, cause: Option<&PendingRule>) -> HostResult<bool> {
        let directory = self.application.directory.upgrade();
        let (Some(cause), Some(directory)) = (cause, directory) else {
            return Ok(false);
        };
        directory.catalog.superseded(cause)
    }

    fn deferred_scan(&self, ingress: u64) -> HostResult<Option<DeferredScan>> {
        let bytes = self.core.store().deferred_scan(ingress)?;
        let scan = bytes.map(|bytes| rmp_serde::from_slice(&bytes));
        Ok(scan.transpose()?)
    }
}

/// When a queued rule that did not finish runs again.
#[derive(Clone, Copy)]
pub(in crate::directory) enum RuleRetry {
    At(u64),
    /// When somebody can say whether a delegation of the session was revoked that
    /// made the change, or at this time, when an allowance renews.
    Undecided(Option<u64>),
    /// When an instance of the space, whose plan this build refuses, may have
    /// another one (LIFE-98).
    Reopened,
}

/// A change of another space, for which rules run here.
struct Remote<'a> {
    cause: &'a PendingRule,
    /// The spaces whose turns this evaluation has.
    held: &'a BTreeSet<SpaceId>,
    /// The other spaces that the rules have to read and that had no turn to
    /// give. The rules that need them have not run.
    busy: &'a mut BTreeSet<SpaceId>,
    /// See [`Evaluated::opens`].
    opens: &'a mut Option<u64>,
    /// Whether a rule of the instance waits for the space that has changed.
    waits: bool,
}

/// What an evaluation for a change of another space left.
struct Evaluated {
    /// When the allowance renews for which an event waits.
    retry: Option<u64>,
    /// When to try the rules again that wait for a Home.
    opens: Option<u64>,
    /// The spaces for whose turns a rule waits.
    busy: BTreeSet<SpaceId>,
    /// The instances whose rules wait for a plan that this build accepts.
    waiting: BTreeSet<[u8; 32]>,
    /// Whether a rule that runs as a person did not run.
    unrun: bool,
    /// A rule for the person can still run once the home answers.
    needs_word: bool,
}

impl Live {
    /// Sends the events in the space scope that a change in another space
    /// causes. They run as the creators of their instances (VIEW-90). The caller
    /// has the turns of `held`. If a rule or its handler has to read another
    /// space that has no turn to give, the rule waits, and the result names the
    /// space (VIEW-95). Otherwise this then refuses events that will not be sent, as
    /// far as the allowance permits, and evaluates the rules again, which can read
    /// the errors. A refusal does not wait for a Home that other rules need.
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
        let evaluated;
        (self, evaluated) = self.evaluate_cause(cause, peer, current, held, settings)?;
        let Evaluated {
            mut retry,
            mut opens,
            mut busy,
            mut waiting,
            unrun,
            needs_word,
        } = evaluated;
        if needs_word {
            // Leave the person's events pending. The creators may have sent
            // theirs, or still need an allowance or a Home.
            let at = retry.into_iter().chain(opens).min();
            return Ok((self, Some(RuleRetry::Undecided(at)), busy));
        }
        // The events that the change made due use the allowance first. The rest is
        // for the refusals. A rule that waits for a turn has not said yet what is
        // due, and the allowance can have renewed since an event was held back.
        let time = self.issue_time()?;
        if !busy.is_empty() || retry.is_some_and(|at| i64::try_from(at).is_ok_and(|at| at <= time))
        {
            let retry = retry.into_iter().chain(opens).min();
            return Ok((self, retry.map(RuleRetry::At), busy));
        }
        let path = self.core.store().path();
        let replaced = restore::replaced_issues(path, cause.id)?;
        let earlier = replaced.iter().copied().collect::<HashSet<_>>();
        let mut left = if retry.is_some() {
            replaced
        } else if opens.is_some() {
            // The person of the change can still send the others.
            let mut held = BTreeSet::new();
            for target in self.core.store().queued_issues(cause.id)? {
                if unrun
                    || earlier.contains(&target)
                    || !self.reads_instance(Id::from_bytes(target.instance), cause.writer.actor)?
                {
                    held.insert(target.encode());
                }
            }
            restore::held_calls(path, &held)?
        } else {
            if !self.core.store().queued_issues(cause.id)?.is_empty() {
                restore::release_issues(path, Holder::Cause(cause.id))?;
            }
            // A newer projection may have withdrawn a deferred candidate.
            self.core.store().queued_issues(cause.id)?
        };
        let unsent = unrun && retry.is_none() && opens.is_none() && left.is_empty();
        // The events that this change made due in an instance that did not run stay.
        left.retain(|target| !waiting.contains(&target.instance) || earlier.contains(target));
        if unsent {
            left.push(EventTarget {
                instance: self.instance,
                handler: ISSUE_SCAN,
                owning_row: None,
            });
        }
        // What the refusals of earlier changes record says nothing about this one.
        let unrecorded = unrun && left.iter().all(|target| earlier.contains(target));
        // A later change can have come since the evaluation began.
        let current = current && !self.superseded(Some(cause))?;
        let refusals;
        let change = Some(cause.cut);
        let replaced = |target: &EventTarget| !current || earlier.contains(target);
        (self, refusals) = self.refuse_issues(&cause.writer, change, left, replaced, settings)?;
        waiting.extend(&refusals.unloaded);
        if !refusals.instances.is_empty() {
            for instance in refusals.instances {
                self.publish_response(instance)?;
            }
            // The calls of the creators can read the errors.
            let depth = cause.depth.max(refusals.depth);
            let after = PendingRule {
                depth,
                ..cause.clone()
            };
            let evaluated;
            (self, evaluated) = self.evaluate_cause(&after, peer, current, held, settings)?;
            Evaluated {
                retry,
                opens,
                busy,
                ..
            } = evaluated;
            // Another space can have its turn before this one refuses more.
            let mut queued = self.core.store().queued_issues(cause.id)?;
            queued.retain(|target| !waiting.contains(&target.instance));
            if retry.is_none() && opens.is_none() && (unrecorded || !queued.is_empty()) {
                retry = Some(refusals.deadline.unwrap_or_else(now));
            }
        }
        let retry = retry
            .into_iter()
            .chain(opens)
            .chain(refusals.deadline)
            .min();
        let reopened = busy.is_empty() && !waiting.is_empty();
        let retry = retry
            .map(RuleRetry::At)
            .or(reopened.then_some(RuleRetry::Reopened));
        if retry.is_none() && busy.is_empty() {
            self.abandon_turns(None, Cause::Rule(cause.id));
            self.application.served_causes.remove(&cause.id);
        }
        Ok((self, retry, busy))
    }

    /// Sends the events that `cause` made due, as far as the allowances of their
    /// rules permit.
    fn evaluate_cause(
        mut self,
        cause: &PendingRule,
        peer: Option<&Peer>,
        current: bool,
        held: &BTreeSet<SpaceId>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Evaluated)> {
        let writer = &cause.writer;
        let actor = writer.actor;
        let may_read = self.core.role(actor).is_some_and(Role::can_read)
            && (writer.session.is_none() || peer.is_some())
            && peer.is_none_or(|p| {
                p.access(&self).is_some_and(Role::can_read) && p.verified.live(now()).is_ok()
            });
        // The rows can hold a later change, which is not this person's.
        let admitted = current && may_read;
        let mut retry = None;
        let served = self.application.served_causes.contains(&cause.id);
        let mut unrun = !current && !served;
        let undecided = current && peer.is_some_and(|p| p.awaits_access(&self));
        let mut needs_word = false;
        let mut waiting = BTreeSet::new();
        let mut busy = BTreeSet::new();
        let mut opens = None;
        let batch = self.cut()?.batch;
        let mut all = Fired::default();
        let mut watching = BTreeSet::new();
        let mut unknown = BTreeSet::new();
        let mut round = Round::new(&self.application, false);
        let mut instances: Vec<_> = self.core.rule_instances().map(|i| i.instance_id).collect();
        let first = self.application.next_instance.take();
        if let Some(first) = instances.iter().position(|id| Some(*id) == first) {
            instances.rotate_left(first);
        }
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
                needs_word |= personal && readable && undecided;
                // A writer can be between its commit and the queue. This is
                // certain with the turn of the source.
                if personal && may_read && !current && !served && !held.contains(&cause.cut.source)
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
                (writer.began(), person),
                (target, &installed),
                None,
                (
                    None,
                    Some(Remote {
                        cause,
                        held,
                        busy: &mut busy,
                        opens: &mut opens,
                        waits: false,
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
            if changed.any() {
                self.publish_evaluation(target)?;
            }
            all.merge(changed);
        }
        let scan = Scan {
            request: None,
            writer: writer.clone(),
            personal: current,
            handler: if writer.session.is_some() {
                RESTRICTED_SCAN
            } else {
                ISSUE_SCAN
            },
            batch,
        };
        let mut queued = VecDeque::new();
        self = self.follow(&scan, cause.depth + 1, &all, &mut queued)?;
        if !queued.is_empty() {
            self = self.drain_issues(peer, settings)?.0;
        }
        if admitted && busy.is_empty() && waiting.is_empty() && opens.is_none() && retry.is_some() {
            self.application.served_causes.insert(cause.id);
        }
        self.forget_sources(&watching, &unknown)?;
        Ok((
            self,
            Evaluated {
                retry,
                opens,
                busy,
                waiting,
                unrun,
                needs_word,
            },
        ))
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
                && (*space == remote.cause.cut.source || directory.admit_local(*space).is_ok())
        });
        let waiting = !waits.is_empty();
        remote.waits |= waits.contains(&remote.cause.cut.source);
        remote.busy.append(&mut waits);
        waiting
    }

    /// Whether this evaluation read the rows that `cut` left in its space, or no
    /// rows of that space.
    fn read_at(&self, cut: RuleCut) -> bool {
        let observed = self.notes.observed.borrow();
        observed.get(&cut.source).is_none_or(|read| {
            read.cut.head().is_some_and(|head| {
                let p = head.root.positions();
                (p.generation, p.space_position) == (cut.generation, cut.position)
            })
        })
    }

    /// Leaves what `causes` still hold to `later`, a change of the same space that
    /// has replaced them (VIEW-95). The evaluation for that change sends the events
    /// of the creators and refuses the others.
    pub(in crate::directory) fn replace_causes(
        mut self,
        causes: &[PendingRule],
        later: &PendingRule,
    ) -> HostResult<Self> {
        for cause in causes {
            self.abandon_turns(None, Cause::Rule(cause.id));
            self.application.served_causes.remove(&cause.id);
            if self.core.store().queued_issues(cause.id)?.is_empty() {
                continue;
            }
            let path = self.core.store().path();
            restore::release_issues(path, Holder::Cause(cause.id))?;
            restore::replace_issues(path, cause.id, later.id)?;
        }
        Ok(self)
    }

    /// Refuses `targets`, each for the person whose act it waited for. That is
    /// `writer` for those without a record. A call whose event is refused reads
    /// as an error, and its event is not sent any more (LANG-136). A refusal uses
    /// the allowance of the rule as a run does, and waits for it too (VIEW-69).
    /// A target without an owning row stands for a rule as a whole, which can be
    /// evaluated many times for one `change`. The refusal is recorded once.
    /// `replaced` tells whether a later change took the place of the one that a
    /// target waited for.
    fn refuse_issues(
        mut self,
        writer: &RuleWriter,
        change: Option<RuleCut>,
        targets: Vec<EventTarget>,
        replaced: impl Fn(&EventTarget) -> bool,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Refusals)> {
        let mut refusals = Refusals::default();
        let change = change.map(|cut| {
            let numbers = [cut.generation, cut.position].map(u64::to_le_bytes);
            let bytes = [&cut.source[..], &numbers.concat()].concat();
            commonfabric_core_ir::bundle::content_hash(&bytes)
        });
        // The events of this interval by rule, instance and label class, and the
        // allowances that these have used up.
        let mut used = BTreeMap::new();
        let mut spent = HashSet::new();
        let pins = restore::issue_pins(self.core.store().path(), &targets)?;
        'targets: for (target, pin) in targets.into_iter().zip(pins) {
            let charge = |call: &HeldCall| {
                let (rule, label) = call.charge();
                (target.instance, rule, label.to_vec())
            };
            let charge = pin.as_ref().and_then(|pin| pin.call.as_ref()).map(charge);
            if charge.as_ref().is_some_and(|charge| spent.contains(charge)) {
                refusals.waiting.insert(target.encode());
                continue;
            }
            let (writer, depth, call) = match pin {
                Some(pin) => (pin.writer(), pin.depth.max(1), pin.call),
                None => (writer.clone(), 1, None),
            };
            let actor = writer.actor;
            let held = call.is_some();
            let call = match call.zip(target.owning_row) {
                Some((call, marker)) => match self.refused_call(target.instance, marker, call)? {
                    Record::Found(call) => Some(*call),
                    Record::Gone => None,
                    Record::Unloaded => {
                        refusals.unloaded.insert(target.instance);
                        continue;
                    }
                },
                None => None,
            };
            if let Some(call) = &call
                && self
                    .reader
                    .borrow_mut()
                    .read(|s| s.get(call.relation, &call.marker))?
                    .is_some()
            {
                restore::materialized_issue(self.core.store().path(), target)?;
                // The server can have stopped before the calls ran that wait for
                // this one.
                refusals.add(target.instance, depth);
                continue;
            }
            if let Some((refused, charge)) = call.as_ref().zip(charge) {
                let rule = &refused.installed.plan.rules[&RuleId(refused.call.rule)];
                let allowance = Allowance::at(&rule.budget, self.issue_time()?);
                let usage = match used.entry((target.instance, refused.call.rule)) {
                    Entry::Occupied(usage) => usage.into_mut(),
                    Entry::Vacant(slot) => slot.insert(self.usage(refused, &target, allowance)?),
                };
                let label = refused.call.label()?.class_shape();
                let class = LabelStore::open(self.core.store())?.find_class(&label);
                let count = class.map_or(0, |class| usage.get(&class).copied().unwrap_or(0));
                // A rule that may send nothing can still refuse.
                if count > 0 && !allowance.permits(count) {
                    let renews = allowance.renews_at();
                    refusals.deadline = refusals.deadline.into_iter().chain([renews]).min();
                    refusals.waiting.insert(target.encode());
                    spent.insert(charge);
                    continue;
                }
            }
            // The refusal of an event without a call does not say why.
            let id = Id::from_bytes(target.instance);
            let reason = if !held {
                ReasonClass::Unavailable
            } else if !self.core.role(actor).is_some_and(Role::can_write) {
                ReasonClass::Role(Role::Writer)
            } else if !self.reads_instance(id, actor)? {
                ReasonClass::NotFound
            } else if replaced(&target) {
                ReasonClass::Unavailable
            } else {
                ReasonClass::ENDED
            };
            self = self.with_ingress()?;
            let time = self.issue_time()?;
            let mut key = target.owning_row.or(change).map(|key| key.to_vec());
            let entry = loop {
                let first = key.is_some();
                match self.application.reserved()?.admit(
                    actor,
                    target,
                    key.take(),
                    now() as i64,
                    now() as i64,
                )? {
                    Some(Admission::New(entry)) => break entry,
                    // An earlier evaluation recorded it, in this admission or before.
                    Some(Admission::InFlight { .. } | Admission::Redelivery { .. })
                        if target.owning_row.is_none() =>
                    {
                        continue 'targets;
                    }
                    // The server stopped between this refusal and the record of
                    // the call's error.
                    Some(Admission::Redelivery { .. }) if first => (),
                    _ => return Err("Missing refusal ingress".into()),
                }
            };
            let mut effects = Effects::default();
            effects.writer = writer.proof;
            let mut overlay = EventOverlay::new(EventOutcome::Refused(RefusalReason::from(reason)));
            let mut hash = [0; 32];
            let mut seed = [0; 32];
            let mut store = self.core.into_store()?;
            if let Some(refused) = &call {
                overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                hash = refused.installed.hash.0;
                seed = refused.marker;
                let label = refused.call.label()?;
                let class = LabelStore::open(&store)?
                    .write(&mut store, |tx| tx.intern_class_shape(&label))?;
                let usage = used.entry((target.instance, refused.call.rule));
                *usage.or_default().entry(class).or_insert(0) += 1;
                let marker = Marker {
                    id: refused.marker,
                    instance: target.instance,
                    owner: refused.call.owner,
                    partition: refused.call.partition,
                    class,
                    depth,
                    actor: actor.0,
                    time,
                    request: None,
                    outcome: Outcome::Failed(reason, class),
                };
                let row = marker.row(
                    &refused.installed.plan,
                    RuleId(refused.call.rule),
                    store.indexes(refused.relation)?,
                );
                overlay.upserts.push((refused.relation, row));
            }
            let report = commit(
                &mut store,
                &mut self.application.sequencing,
                &self.application.effects,
                call.as_ref().map(|refused| &**refused.installed.plan),
                entry.queue(hash, vec![], None, time, seed),
                (overlay, vec![], effects),
                None,
            )?;
            let recorded = |(_, o): &(_, EventOutcome)| o.applied() == call.is_some();
            if held && report.outcomes.iter().any(recorded) {
                restore::materialized_issue(store.path(), target)?;
            }
            if call.is_some() && !report.changed.is_empty() {
                refusals.add(target.instance, depth);
                if let Some(directory) = self.application.directory.upgrade() {
                    let mut chains = directory.chains.lock().unwrap();
                    chains
                        .entry(self.application.space_id)
                        .or_default()
                        .fired(depth);
                }
            }
            let store =
                Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        Ok((self, refusals))
    }

    /// How many events the rule of `refused` sent or refused in the interval of
    /// `allowance` for the instance of `target`, for each label class of a trigger.
    fn usage(
        &self,
        refused: &RefusedCall,
        target: &EventTarget,
        allowance: Allowance,
    ) -> HostResult<BTreeMap<u32, usize>> {
        let instance = Stored::Bytes(target.instance.to_vec());
        let store = self.core.store();
        let mut usage = BTreeMap::new();
        for row in store.read(|s| s.scan_relation(refused.relation))? {
            if row.fields.get(&0) == Some(&instance)
                && let Some(&Stored::Int(at)) = row.fields.get(&6)
                && allowance.covers(at)
            {
                *usage.entry(row.labels.existence).or_default() += 1;
            }
        }
        Ok(usage)
    }

    /// Where to record that `call` was refused.
    fn refused_call(
        &self,
        instance: [u8; 32],
        marker: [u8; 32],
        call: HeldCall,
    ) -> HostResult<Record> {
        let id = Id::from_bytes(instance);
        let Some(row) = self.reader.borrow_mut().read(|s| s.instance(id))? else {
            return Ok(Record::Gone);
        };
        let installed = match self.installed_plan(id, row.plan)? {
            Delayed::Ready(installed) => *installed,
            Delayed::Refused => return Ok(Record::Unloaded),
            Delayed::Gone => return Ok(Record::Gone),
        };
        let relation = RelationKey {
            lineage: installed.plan.header.lineage,
            relation: RelationId(call.rule),
        };
        if !installed.plan.rules.contains_key(&RuleId(call.rule)) {
            return Ok(Record::Gone);
        }
        Ok(Record::Found(Box::new(RefusedCall {
            installed,
            relation,
            marker,
            call,
        })))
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
        let began = RuleWriter::new(actor, Some(peer)).began();
        let (mut live, changed, held) = self.evaluate_issues(
            (began, Some((actor, Some(peer)))),
            (instance, installed),
            Some(view),
            (None, None),
            &mut round,
            settings,
        )?;
        let held = held.map(|at| at.max(round.next()));
        if changed.any() {
            live.publish_response(instance)?;
            let writer = RuleWriter::new(actor, Some(peer));
            let scan = Scan {
                request: None,
                handler: if writer.session.is_some() {
                    RESTRICTED_SCAN
                } else {
                    ISSUE_SCAN
                },
                writer,
                personal: true,
                batch: live.cut()?.batch,
            };
            let mut queued = VecDeque::new();
            live = live.follow(&scan, 1, &changed, &mut queued)?;
            if !queued.is_empty() {
                live = live.drain_issues(Some(peer), settings)?.0;
            }
        }
        Ok((live, changed.any(), held))
    }

    /// A creator's call has no marker until the creator can do its writes.
    /// Queue a scan on an effective increase, including a first grant. The grant carries no
    /// session for personal events. The ordinary scan keeps any work that
    /// exceeds this turn's allowance and resumes it after a restart.
    pub(in crate::directory) fn creators_promoted(
        mut self,
        change: &commonfabric_core_store::members::Change,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        use commonfabric_core_store::{events::enqueue_internal, members::Subject};
        let mut scans = Vec::new();
        for row in self.core.rule_instances() {
            let actor = row.created_by;
            let Some((own, everyone)) = self.core.store().members().entries(actor)? else {
                continue;
            };
            let before = match change.subject {
                Subject::Principal(person) if person == actor => change.before.max(everyone),
                Subject::Everyone => change.before.max(own),
                _ => continue,
            };
            let after = self.core.role(actor);
            if after <= before {
                continue;
            }
            let id = row.instance_id;
            let Some(instance) = self.reader.borrow_mut().read(|s| s.instance(id))? else {
                continue;
            };
            scans.push((
                actor,
                EventTarget {
                    instance: *id.as_bytes(),
                    handler: RESTRICTED_SCAN,
                    owning_row: Some(instance.plan.0),
                },
            ));
        }
        for (actor, target) in scans {
            self = self.with_ingress()?;
            let scan = self
                .application
                .reserved()?
                .reserve_internal(actor, target)
                .ok_or("Missing ingress for a creator's events")?;
            let mut store = self.core.into_store()?;
            let batch = store.read(|s| Ok(s.image_positions()?.batch))?;
            store.write(|w| enqueue_internal(w, &scan, Some(batch)))?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
            self = self
                .drain_issue_scan(Some(scan.ingress()), None, settings)?
                .0;
        }
        Ok(self)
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

    pub(in crate::directory) fn embedding_keys_enabled(&self, plan: &ExecutablePlan) -> bool {
        let services = &self.application.effects;
        !services.embeddings.is_empty()
            && row_embeddings(plan).any(|key| {
                let sink = &plan.effects[&EffectId(key.rule.0)].sink;
                services
                    .service(sink)
                    .is_some_and(|s| services.embeddings.contains_key(&s.spec.sink_id))
            })
    }

    /// A row key is a standing consumer of its request, even when no page
    /// is open. It reads and asks as the writer of this commit.
    fn embedding_keys(
        &self,
        (actor, peer): Person<'_>,
        payer: PrincipalId,
        (instance, installed): ([u8; 32], &InstancePlan),
        unattended: bool,
    ) -> Option<Vec<super::super::demand::Missing>> {
        if !self.embedding_keys_enabled(&installed.plan) {
            return Some(Vec::new());
        }
        let keys = row_embeddings(&installed.plan);
        let limit = peer.and_then(|p| p.limit(self));
        let mut execution = self.execution();
        execution.began = Some(payer);
        execution.unattended = unattended;
        let mut rows = execution.project_with(
            actor,
            peer,
            instance,
            installed,
            false,
            &mut LabelDictionary::new(),
            None,
            limit.as_ref(),
        )?;
        let requests = rows.requests.as_ref()?;
        let (session, _) = rows.policy.session(&rows.session, 0, &rows.labels).ok()?;
        let (bindings, authority) = Default::default();
        let verified = installed.plan.verified();
        let eval = commonfabric_core_exec::eval::Evaluator::new(
            &verified,
            &rows.world,
            &session,
            &self.application.identity,
            &bindings,
            &authority,
        );
        requests.wait_for_requests();
        let mut missing = Vec::new();
        for key in keys {
            key.collect(&eval, &mut rows.labels);
            missing.extend(
                requests
                    .take_missing()
                    .into_iter()
                    .filter(|m| m.rule == key.rule),
            );
        }
        Some(missing)
    }

    /// Loads the inputs without running the trigger or sending any event.
    fn rule_projection(
        &self,
        peer: Option<&Peer>,
        (actor, payer, unattended): (PrincipalId, PrincipalId, bool),
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        whole: bool,
    ) -> Option<Projection> {
        let named = (!whole)
            .then(|| crate::exec_core::cursor::rule(&installed.plan, rule))
            .flatten();
        let windows = Default::default();
        let mut execution = self.execution();
        execution.windows = peer.map(|_| &windows);
        // What the rule reads counts for the chain that led to it.
        execution.began = Some(payer);
        execution.unattended = unattended;
        let actor = peer.map_or(actor, |peer| peer.session.principal);
        let labels = &mut LabelDictionary::new();
        let mut projected =
            execution.project_with(actor, peer, instance, installed, false, labels, named, None)?;
        if let Some(peer) = peer {
            let trail = Trail::new(instance);
            projected = self.compose_projection(peer, installed, false, projected, &trail)?;
        }
        Some(projected)
    }

    /// The rows that the trigger query of `rule` reads, and what it sends. `whole`
    /// loads all rows of the instance.
    fn rule_events(
        &self,
        verified: &VerifiedPlan<'_>,
        peer: Option<&Peer>,
        actor: (PrincipalId, PrincipalId, bool),
        (instance, installed): ([u8; 32], &InstancePlan),
        (rule, turn): (RuleId, Turn),
        whole: bool,
    ) -> Option<(Projection, Result<Sent, Failure>)> {
        let mut projected =
            self.rule_projection(peer, actor, (instance, installed), rule, whole)?;
        let session = projected
            .policy
            .session(&projected.session, 0, &projected.labels);
        let (caller, _) = session.ok()?;
        if let Some(requests) = &projected.requests {
            requests.wait_for_requests();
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

    fn directory(&self) -> Option<Arc<crate::directory::create::Shared>> {
        self.application.directory.upgrade()
    }

    /// For whom a chain goes on that `began` names, with their limits. None if the
    /// limits are not known.
    pub(super) fn continues(
        &self,
        began: PrincipalId,
    ) -> HostResult<Option<(PrincipalId, Option<Arc<Peer>>)>> {
        if began == NOBODY {
            return Ok(None);
        }
        if !names_limits(&began.0) {
            return Ok(Some((began, None)));
        }
        let limits = self.core.store().cause_limits(&began.0)?;
        let limits = limits.and_then(|bytes| SessionLimits::read(began.0, bytes));
        let directory = self.directory();
        let peer = limits.map(|limits| Peer::limited(&limits, directory.as_deref()));
        let peer = peer.transpose()?;
        Ok(peer.map(|peer| (peer.session.principal, Some(peer))))
    }

    /// Checks that `due` leaves out no row of the list with an event to send.
    fn check_rows(
        &self,
        verified: &VerifiedPlan<'_>,
        peer: Option<&Peer>,
        billing: (PrincipalId, PrincipalId, bool),
        place @ (instance, _): ([u8; 32], &InstancePlan),
        rule: RuleId,
        (due, listed, reads_as): (&Due, &Listed, PrincipalId),
    ) -> HostResult<()> {
        let Some(mut owed) = self.owed_rows(instance, rule, reads_as, due) else {
            return Ok(());
        };
        // Until end_turn, events held in an earlier pass or left for
        // another cause are still in this evaluation's list.
        owed.extend(&listed.held);
        owed.extend(&listed.others);
        let relation = RelationKey {
            lineage: verified.executable().header.lineage,
            relation: RelationId(rule.0),
        };
        let mut turn = Turn::default();
        while !turn.is_over() {
            let rows = self.rule_events(verified, peer, billing, place, (rule, turn), true);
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
    /// they belong to the space and can read the instance.
    fn creator(&mut self, instance: [u8; 32]) -> HostResult<Option<(PrincipalId, Arc<Peer>)>> {
        let id = Id::from_bytes(instance);
        let Some(creator) = self.core.instance_creator(id) else {
            return Ok(None);
        };
        if self.core.role(creator).is_none() {
            self.application.creators.remove(&creator);
            return Ok(None);
        }
        if !self.reads_instance(id, creator)? {
            if let Some(creator) = self.application.creators.get_mut(&creator) {
                creator.reads.remove(&instance);
            }
            return Ok(None);
        }
        let entry = match self.application.creators.entry(creator) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(slot) => slot.insert(Creator {
                peer: Peer::detached(creator)?,
                reads: Default::default(),
            }),
        };
        Ok(Some((creator, entry.peer.clone())))
    }

    /// Records which instances of other spaces a rule read in the server's own
    /// session, so that what was loaded of them is kept until they change.
    fn record_reads(
        &mut self,
        peer: Option<&Peer>,
        (instance, rule): ([u8; 32], RuleId),
        projected: &Projection,
    ) {
        let Some(peer) = peer else { return };
        let creator = self.application.creators.get_mut(&peer.session.principal);
        let Some(creator) = creator.filter(|creator| creator.peer.id == peer.id) else {
            return;
        };
        let foreign = self.notes.foreign.get_mut();
        let first = |handle| (peer.id, handle, PlanHash([0; 32]), InterfaceId(0));
        let loaded = |&handle: &Id| {
            let next = foreign.range(first(handle)..).next();
            next.is_some_and(|(key, _)| (key.0, key.1) == (peer.id, handle))
        };
        let read = projected.dependencies.iter().copied().map(Id::from_bytes);
        let read: BTreeSet<_> = read.filter(loaded).collect();
        let rules = creator.reads.entry(instance).or_default();
        if read.is_empty() {
            rules.remove(&rule);
        } else {
            rules.insert(rule, read);
        }
        if rules.is_empty() {
            creator.reads.remove(&instance);
        }
    }

    /// The instances of other spaces that calls last read in the server's own
    /// sessions, each with its session, and at most [`KEPT`] of them. A creator
    /// who may no longer write and an instance that was removed have none.
    pub(in crate::directory) fn creator_reads(&mut self) -> BTreeSet<([u8; 32], Id)> {
        let core = &self.core;
        let creators = &mut self.application.creators;
        creators.retain(|&person, _| core.role(person).is_some_and(Role::can_write));
        if self.notes.foreign.get_mut().is_empty() {
            return Default::default();
        }
        let reads = creators.iter_mut().flat_map(|(&person, creator)| {
            let created = |&instance: &_| core.instance_creator(Id::from_bytes(instance));
            creator
                .reads
                .retain(|instance, _| created(instance) == Some(person));
            let peer = creator.peer.id;
            let read = creator.reads.values().flat_map(BTreeMap::values).flatten();
            read.map(move |&handle| (peer, handle))
        });
        let mut kept = BTreeSet::new();
        for read in reads {
            kept.insert(read);
            if kept.len() == KEPT {
                break;
            }
        }
        kept
    }

    /// Evaluates the trigger queries and sends the events that have no marker, as
    /// many as the `round` and the allowance of each rule permit (VIEW-112).
    /// Returns whether this changed anything, and when to send the others.
    /// The event of the person who `began` the chain led to the evaluation, or
    /// that of `NOBODY` whose authority the chain can use. They are also the
    /// `person` whose own events it sends, while they may read.
    fn evaluate_issues(
        mut self,
        (began, person): (PrincipalId, Option<Person<'_>>),
        (instance, installed): ([u8; 32], &InstancePlan),
        view: Option<ViewId>,
        (mut local, mut remote): (Option<&mut LocalScan>, Option<Remote<'_>>),
        round: &mut Round,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Fired, Option<u64>)> {
        self.publish_due()?;
        let source = local.as_ref().map(|scan| scan.batch);
        let cause = remote.as_ref().map(|remote| remote.cause.id);
        let causer = local.as_ref().map(|scan| scan.writer.clone());
        let causer = causer.or_else(|| remote.as_ref().map(|remote| remote.cause.writer.clone()));
        // A run that starts because a page is read has no press.
        let presses = causer.as_ref().map(|writer| writer.presses.clone());
        let limits = match &causer {
            Some(writer) => writer.limits.clone(),
            None => {
                let peer = person.and_then(|(_, peer)| peer);
                peer.and_then(|peer| peer.verified.limits()).cloned()
            }
        };
        let presses = presses.unwrap_or_default();
        // Requests count for this person also after their session has ended.
        let payer = causer
            .as_ref()
            .map(|writer| writer.actor)
            .or_else(|| person.map(|(actor, _)| actor))
            .unwrap_or(began);
        let unattended = began == NOBODY;
        let began = (began, limits.as_deref());
        // When to try again, and when to because of a Home alone.
        let mut retry = None;
        let mut opens = None;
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
        let mut fired = Fired::default();
        if source.is_some()
            && let Some((actor, peer)) = person
            && self.core.role(actor).is_some_and(Role::can_write)
            && peer.is_none_or(|p| p.access(&self).is_some_and(Role::can_write))
        {
            let missing =
                self.embedding_keys((actor, peer), payer, (instance, installed), unattended);
            // Keep the writer and session of the commit until its projection
            // loads. A space with only search keys has no other rule to wake it.
            let missing = missing.unwrap_or_else(|| {
                const PROJECTION_RETRY_MS: u64 = 1000;
                retry = Some(now().saturating_add(PROJECTION_RETRY_MS));
                Vec::new()
            });
            for batch in missing.chunk_by(|a, b| a.rule == b.rule) {
                let reader = Reader {
                    actor,
                    peer,
                    consumer: Consumer::Rule(batch[0].rule.0.into()),
                    cause: Some(began),
                    payer: Some(payer),
                    unattended,
                };
                let (sent, held);
                (self, sent, held) =
                    self.send_for_rule(&reader, (instance, installed), batch, settings)?;
                if sent {
                    self.publish_commit(instance)?;
                    let depth = local.as_ref().map_or(1, |scan| scan.depth.max(1));
                    fired.evaluated(instance, depth);
                }
                retry = retry.into_iter().chain(held).min();
            }
        }
        let continues = local.as_ref().is_some_and(|scan| scan.retained.is_some());
        let inputs = local
            .as_mut()
            .map(|scan| std::mem::take(&mut scan.inputs))
            .unwrap_or_default();
        let checking_withdrawal = local.as_ref().is_some_and(|scan| !scan.held.is_empty());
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
        let mut passes = if continues {
            Passes::retry(plan)
        } else {
            let local = local.as_ref().map(|scan| scan.depth);
            let depth = local.or_else(|| remote.as_ref().map(|remote| remote.cause.depth));
            let hops = person
                .and_then(|(_, peer)| peer)
                .map_or(0, |peer| peer.verified.hops);
            Passes::after(plan, depth.unwrap_or(hops))
        };
        loop {
            for (&id, rule) in &plan.rules {
                let RulePrincipal::Writer { scope, agent, .. } = rule.principal else {
                    continue;
                };
                if view.is_none()
                    && local.as_ref().is_none_or(|scan| scan.reader)
                    && scope != Scope::PerSpace
                {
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
                // The caller pays for requests, including those of a rule that
                // runs as the creator. A reader has no request allowance.
                let cause_role = person
                    .and_then(|(_, p)| p)
                    .map_or_else(|| self.core.role(payer), |p| p.access(&self));
                let can_request = cause_role != Some(Role::Reader)
                    && self.core.role(actor).is_some_and(Role::can_write);
                let writer = RuleWriter::new(actor, peer);
                // A session with limits can read less than its person.
                let reads_as = runner.reader()?;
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
                // A durable target names the handler. Every writer rule sharing
                // it must complete on every pass to establish withdrawal.
                let attempt = checking_withdrawal.then(|| {
                    let count = incomplete.entry(rule.handler).or_insert(0usize);
                    *count += 1;
                    count
                });
                let place = (instance, installed);
                let due = match &mut *listed {
                    // A retry owes the events that it was kept for.
                    None if continues => Due::Rows(Turn::default(), None),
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
                            (Some(scan), _) => scan.retained.as_ref().and_then(|_| {
                                let held = scan.held.iter().any(|key| key.starts_with(&handler));
                                let after = scan.resumed.get(&id.0);
                                let after = after.map(|a| a.map(|id| id.map(Id::from_bytes)));
                                after.or(held.then(Default::default))
                            }),
                            (None, Some(cause)) => {
                                let held = self.core.store().queued_issues(cause)?;
                                (!held.is_empty()).then(Default::default)
                            }
                            (None, None) => None,
                        };
                        let cause = (&writer, turn_of, reads_as);
                        self.rule_due(place, id, cause, (first, resumes), later, &mut batches)?
                    }
                };
                let mut failed = |live: &mut Self, cause: &dyn std::fmt::Display| {
                    live.report_trigger(instance, installed, id, (actor, full), cause, false);
                    if let Some(scan) = local.as_mut() {
                        scan.failed.insert(id.0);
                    }
                };
                let billing = (actor, payer, unattended);
                let checks = crate::exec_core::cursor::check_loads();
                if checks && let Some(listed) = listed.as_ref() {
                    self.check_rows(
                        &verified,
                        peer,
                        billing,
                        place,
                        id,
                        (&due, listed, reads_as),
                    )?;
                }
                let is_settled = matches!(due, Due::Nothing(_));
                let (turn, state) = match due {
                    Due::Nothing(_) if checks && listed.is_none() => (Turn::default(), None),
                    Due::Nothing(outcome) => {
                        // A paused list can still depend on another instance.
                        if listed.is_none() {
                            self.record_call_reads(place, id, &BTreeSet::new());
                        }
                        if let Err(failure) = outcome {
                            failed(&mut self, &failure);
                        } else if let Some(count) = attempt {
                            *count -= 1;
                        }
                        continue;
                    }
                    Due::Rows(turn, state) => (turn, state.map(|state| *state)),
                };
                let cut = self.cut()?;
                let from_home = super::super::root::query_reads_home(plan, rule.query);
                let closed = match from_home {
                    true => self.closed_homes(actor, peer),
                    false => BTreeMap::new(),
                };
                if let Some(&at) = closed.values().max() {
                    if !self.superseded(remote.as_ref().map(|r| r.cause))? {
                        opens = opens.into_iter().chain([at]).min();
                        if let Some(scan) = local.as_mut() {
                            scan.wait_for(&closed, instance, rule.handler);
                        }
                    }
                    continue;
                }
                let time = now() / 1000;
                let mut elapsed = std::time::Duration::ZERO;
                let before = self.notes.busy_sources.take();
                let others = self.notes.remote_dependencies.take();
                let check = crate::exec_core::cursor::check_loads();
                #[cfg(test)]
                let between = self.application.between_rule_reads.take();
                #[cfg(test)]
                let check = check || between.is_some();
                let rows = binding::Reader::with_snapshot(&self.reader, time, || {
                    let compare = check.then(|| turn.clone());
                    let evaluate = |turn, whole| {
                        self.rule_events(&verified, peer, billing, place, (id, turn), whole)
                    };
                    let start = std::time::Instant::now();
                    let rows = evaluate(turn, false);
                    elapsed = start.elapsed();
                    if let Some(compare) = compare {
                        #[cfg(test)]
                        if let Some(act) = between {
                            act();
                            // The full load asks for the space again.
                            self.notes.foreign.borrow_mut().clear();
                        }
                        let mut asked = self.notes.remote_dependencies.borrow().clone();
                        asked.extend(&*self.notes.busy_sources.borrow());
                        let again = self
                            .notes
                            .comparable(&asked)
                            .then(|| evaluate(compare, true));
                        if let Some(again) = again.filter(|_| self.notes.comparable(&asked)) {
                            let [some, all] = [&rows, &again].map(|rows| {
                                let (projected, sent) = rows.as_ref()?;
                                Some(comparable(plan, id, sent, &projected.labels))
                            });
                            assert_eq!(some, all, "CF_CHECK_LOADS: events of rule {id:?}");
                        }
                    }
                    rows
                })?;
                let busy = self.notes.busy_sources.replace(before);
                let read = self.notes.remote_dependencies.replace(others);
                self.notes.remote_dependencies.get_mut().extend(&read);
                #[cfg(test)]
                if let Some(act) = self.application.after_rule_read.take() {
                    act();
                }
                // The Home can close during the evaluation. A rule that asks
                // whether the wish is ready then sends something else, or
                // nothing.
                let closed = match from_home {
                    true => self.closed_homes(actor, peer),
                    false => BTreeMap::new(),
                };
                let mut event_depth = passes.depth();
                if let Some((projection, _)) = &rows {
                    for input in &projection.dependencies {
                        if let Some(&depth) = inputs.get(input) {
                            event_depth = event_depth.max(depth);
                        }
                    }
                }
                if sources::watches(rule)
                    && let Some(causer) = &causer
                {
                    let mut added = BTreeSet::new();
                    if let Some((projected, sent)) = &rows {
                        let person = sources::by_person(plan, rule, &projected.policy);
                        let open = read.is_disjoint(&self.notes.remote.borrow().closed);
                        let whole = full
                            && busy.is_empty()
                            && closed.is_empty()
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
                    let chain = (causer, event_depth.saturating_sub(1));
                    self.evaluate_later(&added, occupied, chain)?;
                }
                if let Some(remote) = &mut remote {
                    let mut missing = busy.clone();
                    // What a person's change made due is in the rows that this
                    // change left. A later change is not theirs.
                    if firing::personal(&rule.principal) && !self.read_at(remote.cause.cut) {
                        missing.insert(remote.cause.cut.source);
                    }
                    // The events of an instance's rules keep the order of the rules, so a
                    // rule also waits if an earlier one does.
                    if remote.waits {
                        missing.insert(remote.cause.cut.source);
                    }
                    if self.waits(remote, &missing) {
                        continue;
                    }
                }
                self.notes.busy_sources.get_mut().extend(busy);
                let Some((mut projected, sent)) = rows else {
                    let cause = if full {
                        "the rows could not be loaded for the principal it runs as"
                    } else {
                        "the rows could not be loaded without the person's own session"
                    };
                    failed(&mut self, &cause);
                    continue;
                };
                if let Some(&at) = closed.values().max() {
                    if !self.superseded(remote.as_ref().map(|r| r.cause))? {
                        opens = opens.into_iter().chain([at]).min();
                        if let Some(scan) = local.as_mut() {
                            scan.wait_for(&closed, instance, rule.handler);
                        }
                    }
                    continue;
                }
                self.record_reads(peer, (instance, id), &projected);
                let requests = projected.requests.take();
                if view.is_none() {
                    self.record_call_reads((instance, installed), id, &projected.dependencies);
                }
                if let Some(requests) = &requests {
                    let waiting = requests.take_waiting();
                    restore::record_causes(self.core.store(), &waiting, began)?;
                }
                let Sent {
                    events,
                    failed: rows,
                    left,
                    evaluated,
                    shared_responses,
                    responses,
                    ..
                } = match sent {
                    Ok(sent) => sent,
                    Err(Failure::Waiting) => continue,
                    Err(failure) => {
                        failed(&mut self, &failure);
                        // The rows that the query reads decide what it costs.
                        if !continues && matches!(failure, Failure::Bound(..)) {
                            let rule = (instance, installed);
                            self.settle_rule(rule, id, reads_as, (cut, Err(failure)), &projected)?;
                        }
                        continue;
                    }
                };
                // A person can become able to read a row without a change to it.
                // What a row costs stays the same until its rows change.
                let settles = (rows.iter()).all(|(_, why)| matches!(why, Failure::Bound(..)));
                // A row that failed says nothing about the events of the others.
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
                let asked = missing
                    .iter()
                    .filter_map(|m| responses.get(&Id::from_bytes(m.response)));
                let shared = missing
                    .iter()
                    .any(|m| shared_responses.contains(&Id::from_bytes(m.response)));
                let unsent: BTreeSet<Id> = if shared {
                    evaluated.clone()
                } else {
                    asked.flatten().copied().collect()
                };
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
                        evaluated,
                        responses,
                        elapsed,
                    };
                    let rule = (id, listed.list);
                    self.settle_turn(
                        place,
                        rule,
                        (&writer, turn_of, reads_as),
                        state,
                        taken,
                        &projected,
                    )?;
                }
                let settles = settles && missing.is_empty();
                // Nothing is asked for a creator who has lost access.
                if !missing.is_empty() && !runner.stopped && can_request {
                    let reader = Reader {
                        actor,
                        peer,
                        consumer: Consumer::Rule(id.0.into()),
                        cause: Some(began),
                        payer: Some(payer),
                        unattended,
                    };
                    let (sent, held);
                    (self, sent, held) =
                        self.send_for_rule(&reader, (instance, installed), &missing, settings)?;
                    if sent {
                        self.publish_commit(instance)?;
                        fired.evaluated(instance, event_depth.max(1));
                    }
                    if listed.is_some() {
                        self.wait_for_rate((instance, id, reads_as), &unsent, held);
                    }
                    retry = retry.into_iter().chain(held).min();
                }
                let relation = RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(id.0),
                };
                let time = self.issue_time()?;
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
                let personal = firing::personal(&rule.principal);
                let partition = match scope {
                    Scope::PerSpace => 0,
                    _ => projected.policy.partition,
                };
                let mut unmarked = Vec::new();
                let mut targets = Vec::new();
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
                    if let Some(scan) = local.as_mut() {
                        let key = target.encode();
                        let held = scan.held.contains(&key);
                        if listed.is_none()
                            && let Some(failed) = &scan.retained
                            && (passes.excludes(marker, held) || !held && failed.contains(&id.0))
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
                        arg.label = projected
                            .labels
                            .passed_on(&[&arg.label], LedBy::Declared(&bound))?;
                    }
                    let shape = projected.labels.resolve(&arg.label)?.clone();
                    let owner = match event.owner {
                        Some(row) => *row.as_bytes(),
                        None if projected.configured && scope == Scope::PerUser => actor.0,
                        None => owner(instance, actor.0, scope),
                    };
                    // A read can send an event in the user scope.
                    let call = match personal && scope != Scope::PerUser {
                        true => Some(HeldCall::new(id.0, owner, partition, &shape)?),
                        false => None,
                    };
                    targets.push((target, call));
                    unmarked.push((target, marker, owner, event.owner, arg, shape));
                }
                assert!(
                    !is_settled || unmarked.is_empty(),
                    "CF_CHECK_LOADS: {id:?} was settled with an event to send"
                );
                if unmarked.is_empty() {
                    if listed.is_none() && settles && !continues {
                        let rule = (instance, installed);
                        self.settle_rule(rule, id, reads_as, (cut, Ok(())), &projected)?;
                    }
                    continue;
                }
                let reads_home =
                    super::super::root::handler_reads_home(plan, &plan.handlers[&rule.handler]);
                let closed = if reads_home {
                    self.closed_homes(actor, peer)
                } else {
                    BTreeMap::new()
                };
                let home = closed.values().max().copied();
                let directory = self.application.directory.upgrade();
                let read = (self.application.space_id, instance);
                let writers = crate::directory::restore::issue_writers(
                    self.core.store().path(),
                    source,
                    remote.as_ref().map(|remote| remote.cause.id),
                    (&writer, event_depth, !personal),
                    targets,
                    |writer| {
                        let directory = directory.as_ref();
                        directory.is_some_and(|d| d.waits_to_send(read, writer))
                    },
                )?;
                for ((target, marker, owner, row_owner, arg, shape), (pinned, owns)) in
                    unmarked.into_iter().zip(writers)
                {
                    if !owns || pinned.replaced || personal && !pinned.is(&writer) {
                        // Another session or a commit of the person sends it. If
                        // that has ended by the next interval, this read can.
                        if view.is_some() {
                            retry = retry.into_iter().chain([allowance.renews_at()]).min();
                        }
                        if let Some(listed) = listed {
                            listed.others.extend(row_owner);
                        }
                        continue;
                    }
                    let depth = pinned.depth.max(1);
                    let place = (instance, id);
                    // A later change in the other space refuses what still waits
                    // to run as a person (VIEW-95).
                    let urgent = remote.is_some() && personal;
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
                            && let Some(key) = scan.held.get(&target.encode())
                        {
                            scan.unseen.insert(key.clone());
                        }
                        if let Some(listed) = listed {
                            listed.later.extend(row_owner);
                        }
                        continue;
                    }
                    let used = usage.entry(shape.clone()).or_default();
                    let renews = (!allowance.permits(*used)).then(|| allowance.renews_at());
                    if renews.is_some() || home.is_some() {
                        if let Some(listed) = listed {
                            listed.held.extend(row_owner);
                        }
                        // The cause owns this key until it is tried again or refused.
                        if let Some(scan) = local.as_mut() {
                            scan.deferred.insert(target.encode());
                            scan.homes.extend(closed.keys());
                        }
                        if home.is_none() {
                            retry = retry.into_iter().chain(renews).min();
                            continue;
                        }
                        // The evaluation for a later change can take the event,
                        // as where it waits for a space that is in use.
                        if let Some(Remote { cause, .. }) = &remote {
                            restore::unpin_issue(self.core.store().path(), cause.id, target)?;
                        }
                        if !self.superseded(remote.as_ref().map(|r| r.cause))? {
                            opens = opens.into_iter().chain(renews.max(home)).min();
                        }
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
                        let before = self.notes.busy_sources.take();
                        let mut over_rate = None;
                        let prepared = if let Some((reason, label)) = &refused {
                            observed = label.clone();
                            Err(reason.clone())
                        } else if runner.stopped {
                            // Everyone who reads the space may read its member
                            // list, so the error needs no label for that.
                            Err(call::Reason::role(Role::Writer))
                        } else if reviewed {
                            Err(call::Reason::evidence())
                        } else if agent && !can_request || depth > HOP_LIMIT {
                            Err(call::Reason::budget())
                        } else {
                            let mut execution = self.execution();
                            execution.began = Some(payer);
                            execution.unattended = unattended;
                            let prepared = execution.run(
                                Input::Issue(
                                    peer,
                                    id,
                                    (marker, depth),
                                    &arg,
                                    &projected.labels,
                                    &presses,
                                    can_request,
                                ),
                                installed,
                                instance,
                                rule.handler,
                                &queued,
                                &self.application.effects,
                            );
                            observed = execution.used.refusal(&shape, user.clone())?;
                            over_rate = execution.over_rate.get();
                            prepared
                        };
                        let busy = self.notes.busy_sources.replace(before);
                        // No marker consumes a creator's call while the role for
                        // its write is missing. A later membership change retries it.
                        if !personal
                            && !runner.stopped
                            && matches!(&prepared, Err(reason) if matches!(reason.class(), ReasonClass::Role(required) if self.core.role(actor).is_some_and(|role| role < required)))
                        {
                            self.application.reserved()?.release(&entry);
                            if let Some(listed) = listed {
                                listed.others.extend(row_owner);
                            }
                            if first {
                                *used -= 1;
                            }
                            break;
                        }
                        if let Some(remote) = &mut remote
                            && self.waits(remote, &busy)
                        {
                            self.application.reserved()?.release(&entry);
                            let store = self.core.store();
                            restore::unpin_issue(store.path(), remote.cause.id, target)?;
                            *used -= 1;
                            if let Some(listed) = listed {
                                listed.held.extend(row_owner);
                            }
                            break;
                        }
                        self.notes.busy_sources.get_mut().extend(busy);
                        // Like an event over the rate of its rule, this one is
                        // kept for a later interval.
                        if let Some(at) = over_rate {
                            self.application.reserved()?.release(&entry);
                            *used -= 1;
                            if let Some(scan) = local.as_mut() {
                                scan.deferred.insert(target.encode());
                            }
                            if let Some(listed) = listed {
                                listed.held.extend(row_owner);
                            }
                            retry = retry.into_iter().chain([at]).min();
                            break;
                        }
                        let limited = personal
                            && !peer
                                .map_or_else(|| self.core.role(actor), |p| p.access(&self))
                                .is_some_and(Role::can_write);
                        let mut store = self.core.into_store()?;
                        let class = LabelStore::open(&store)?
                            .write(&mut store, |tx| tx.intern_class_shape(&shape))?;
                        let mut prepared = prepared.unwrap_or_else(|reason| {
                            (
                                EventOverlay::new(EventOutcome::Refused(RefusalReason::Denied(
                                    reason,
                                ))),
                                vec![],
                                Effects::default(),
                            )
                        });
                        let failure = refusal(&prepared.0.commit_decision);
                        if failure.is_some() {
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
                                Outcome::Failed(
                                    failure
                                        .map_or(ReasonClass::Unavailable, |reason| reason.class()),
                                    class,
                                )
                            }
                        };
                        let marker = Marker {
                            id: marker,
                            instance,
                            owner,
                            partition,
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
                            .push((relation, marker.row(plan, id, store.indexes(relation)?)));
                        if limited {
                            let configured = crate::exec_core::install::is_configured(
                                &store,
                                plan.header.lineage,
                                instance,
                            )?;
                            if !store.read(|s| {
                                crate::exec_core::columns::fits_personal(
                                    s,
                                    plan,
                                    (instance, configured, actor),
                                    &prepared.0.upserts,
                                    &prepared.0.deletes,
                                    prepared.2.personal_columns(instance),
                                )
                            })? {
                                // A refusal marker would spend the same allowance.
                                // Leave the call pending until a row is removed.
                                self.core = SpaceInstance::open(store, settings.sender_role)?;
                                settings.configure(&mut self.core);
                                self.application.reserved()?.release(&entry);
                                if first {
                                    *used -= 1;
                                }
                                break;
                            }
                        }
                        // A session can close during evaluation. Its delegation
                        // must still hold at commit, including at the store's
                        // clock. A read grant used in this evaluation belongs
                        // only to the original session. The host records a
                        // refusal without a caller.
                        let restored;
                        let caller = match peer.filter(|_| first) {
                            Some(p)
                                if p.keeps_limits()
                                    || p.verified.has_read_grant()
                                    || (!p.detached && p.active()) =>
                            {
                                Some(p)
                            }
                            Some(p) if let Some(limits) = p.verified.limits() => {
                                let directory = self.application.directory.upgrade();
                                restored = Peer::limited(limits, directory.as_deref())?;
                                Some(&*restored)
                            }
                            _ => None,
                        };
                        if caller.is_none() {
                            prepared.2.writer = peer.and_then(Peer::provenance);
                            prepared.2.creator_delegate = peer.and_then(Peer::creator_delegate);
                        }
                        if !prepared.1.is_empty() {
                            let event = BTreeSet::from([queued.random_seed]);
                            restore::record_causes(&store, &event, began)?;
                        }
                        let forwarded: Vec<_> = prepared
                            .2
                            .others()
                            .map(|(id, _)| *id)
                            .chain(prepared.2.created().map(|(id, _)| id))
                            .filter(|id| *id != instance)
                            .collect();
                        let report = self.application.commit_background(
                            &mut store,
                            self.generation,
                            Some(plan),
                            target,
                            queued,
                            prepared,
                            caller.map(|peer| Caller {
                                peer,
                                message: None,
                                generation: self.generation,
                                signed: None,
                                replay: None,
                            }),
                            calls::Sender::acting(writer.clone(), depth),
                            peer,
                        );
                        if let Err(binding::Error::Io(error)) = &report
                            && error.get_ref().is_some_and(|e| e.is::<WaitingForHome>())
                        {
                            // The next evaluation asks with a fresh view of the
                            // delegation. Keep this call and its allowance.
                            self.core = SpaceInstance::open(store, settings.sender_role)?;
                            settings.configure(&mut self.core);
                            self.application.reserved()?.release(&entry);
                            *used -= 1;
                            if let Some(scan) = local.as_mut() {
                                scan.deferred.insert(target.encode());
                            }
                            if let Some(listed) = listed {
                                listed.held.extend(row_owner);
                            }
                            retry = Some(now());
                            break;
                        }
                        let report = report?;
                        sent = true;
                        let applied = report.outcomes.iter().any(|(_, o)| o.applied());
                        if applied {
                            crate::directory::restore::materialized_issue(store.path(), target)?;
                            self.application.pressed(&report.durable, &presses);
                        }
                        self.application.pending |= !report.outbox.is_empty();
                        // A refusal counts, because the event of another call
                        // can depend on the error.
                        if !report.changed.is_empty() {
                            passes.fired();
                            fired.evaluated(instance, depth);
                            if applied {
                                for target in forwarded {
                                    fired.forwarded(target, depth);
                                }
                            }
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
                        refused =
                            Some((reason.unwrap_or_else(call::Reason::unavailable), observed));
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
            let Some(runner) = runner(&rule.principal, creator, person) else {
                continue;
            };
            let cause = (runner.reader()?, cause_for(runner.actor));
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
        if let Some(scan) = local {
            scan.due = retry;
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
        if let Some(remote) = remote {
            *remote.opens = (*remote.opens).into_iter().chain(opens).min();
            return Ok((self, fired, retry));
        }
        Ok((self, fired, retry.into_iter().chain(opens).min()))
    }
}

impl Live {
    pub(super) fn stage_internal(
        &mut self,
        (source, principal): (&QueuedEvent, PrincipalId),
        instance: [u8; 32],
        request: [u8; 32],
        handler: u32,
        overlay: &mut EventOverlay,
    ) -> HostResult<Option<u64>> {
        let target = EventTarget {
            instance,
            handler,
            owning_row: Some(request),
        };
        // One handler can write to more instances than the block has
        // numbers left. Keep the retry keys of the in-flight events.
        if self.application.reserved()?.needs_ingress() {
            let mut next = self
                .core
                .reserve_application(super::super::admission_config())?;
            self.application
                .reserved()?
                .supply_ingress(next.take_ingress());
        }
        let next = self
            .application
            .reserved()?
            .reserve_internal(principal, target)
            .ok_or("Missing event number")?;
        let ingress = next.ingress();
        stage_firing(source, next, overlay);
        Ok(Some(ingress))
    }
}

/// A branch writes to the shared rows only when the space replays it.
/// Record the scan with the replayed event, including on an interrupted merge.
pub(super) fn stage_replay(
    worker: &mut super::super::Worker,
    store: &mut Store,
    writer: RuleWriter,
    source: &QueuedEvent,
    (instance, hash): ([u8; 32], PlanHash),
    overlay: &mut EventOverlay,
) -> binding::Result<()> {
    let missing = || binding::Error::Format("Missing ingress for a replayed rule");
    let held = worker.admission.as_mut().ok_or_else(missing)?;
    if held.needs_ingress() {
        let mut next = super::super::admission(store).map_err(|_| missing())?;
        held.supply_ingress(next.take_ingress());
    }
    let actor = PrincipalId(source.principal);
    let limited = writer.session.is_some();
    let target = EventTarget {
        instance,
        handler: if limited { RESTRICTED_SCAN } else { ISSUE_SCAN },
        owning_row: Some(hash.0),
    };
    let next = held.reserve_internal(actor, target).ok_or_else(missing)?;
    if let Some(limits) = writer.limits {
        worker.sequencing.scan_limits.push((next.ingress(), limits));
    }
    stage_firing(source, next, overlay);
    Ok(())
}

fn stage_firing(
    source: &QueuedEvent,
    next: commonfabric_core_store::events::InternalEvent,
    overlay: &mut EventOverlay,
) {
    overlay
        .rule_firings
        .push(commonfabric_core_store::sequencer::RuleFiring {
            source_ingress: source.ingress,
            rule: next.target().handler,
            ingress: next.ingress(),
            principal: next.principal().0,
            target: next.target().encode(),
        });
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
    /// The pending call of this exact request, if its page still has it.
    pub(in crate::directory) fn request_marker(
        &self,
        request: &commonfabric_core_store::outbox::Request,
    ) -> HostResult<Option<(RelationKey, Row)>> {
        if request.binding.owning_row.is_none() {
            return Ok(None);
        }
        let key = commonfabric_core_ir::identity::Id::from_bytes(request.binding.instance);
        let Some(source) = self.reader.borrow_mut().read(|s| s.instance(key))? else {
            return Ok(None);
        };
        let Some(installed) = self.installation(key, request.principal, source.plan)? else {
            return Ok(None);
        };
        Ok(marker_row(self, &installed.plan, request).map(|(relation, row, _)| (relation, row)))
    }
}

/// The scan after a receiving verb or a recorded agent answer continues
/// the same chain of events, also when the server stops before it runs.
pub(super) fn continuation(
    writer: &RuleWriter,
    request: Option<[u8; 32]>,
    depth: u32,
) -> HostResult<Vec<u8>> {
    let follow = restore::Follow {
        request,
        presses: vec![],
        immediate: true,
        changed: true,
        personal: true,
        inputs: Default::default(),
        depth: depth.saturating_add(1),
    };
    let queued = DeferredScan::after(writer, follow);
    Ok(rmp_serde::to_vec_named(&queued)?)
}

impl Response {
    /// An agent's answer is another step of the request that started the
    /// run. Both the request and its depth come from the matched marker.
    pub(super) fn continuation(
        &self,
        writer: &RuleWriter,
        overlay: &EventOverlay,
    ) -> HostResult<(u64, Vec<u8>)> {
        let [(_, row)] = &overlay.upserts[..] else {
            return Err("Missing agent marker".into());
        };
        let Some(Stored::Int(depth)) = row.fields.get(&4) else {
            return Err("Missing agent depth".into());
        };
        let [scan] = &overlay.rule_firings[..] else {
            return Err("Missing agent scan".into());
        };
        let bytes = continuation(
            writer,
            Some(self.request.request_id),
            u32::try_from(*depth)?,
        )?;
        Ok((scan.ingress, bytes))
    }

    pub(super) fn finish_agent(
        &self,
        live: &Live,
        installed: &InstancePlan,
        lost: bool,
    ) -> Result<Prepared, Unprepared> {
        let plan = &installed.plan;
        let (relation, mut row, output) = marker_row(live, plan, &self.request)
            .ok_or_else(|| Unprepared::fault("agent marker row"))?;
        let task = crate::connectors::AgentPayload::decode(&self.request.payload_bytes)
            .ok_or(ReasonClass::Invalid)?;
        let actual = if task.unbounded {
            let lease = live
                .core
                .store()
                .read(|s| s.lease(self.request.principal, self.request.request_id))
                .map_err(Unprepared::fault)?;
            lease.and_then(|lease| lease.label)
        } else {
            None
        };
        let response = match &self.result.response {
            OutboxResponse::Ok(_) if lost || (task.unbounded && actual.is_none()) => {
                &OutboxResponse::Unknown
            }
            response => response,
        };
        firing::answer(plan, output, &task.schema, response, &mut row)?;
        let mut effects = Effects::default();
        let mut class = self.result.label;
        if let Some(actual) = actual {
            let labels = LabelStore::open(live.core.store()).map_err(Unprepared::fault)?;
            let base = labels
                .class_shape(class)
                .ok_or_else(|| Unprepared::fault("response label"))?;
            let output = labels
                .class_shape(actual)
                .ok_or_else(|| Unprepared::fault("result label"))?;
            let prior = labels
                .class_shape(
                    *row.field_labels
                        .get(&11)
                        .ok_or_else(|| Unprepared::fault("prior field label"))?,
                )
                .ok_or_else(|| Unprepared::fault("prior label"))?;
            let shape = base.join(output).join(prior);
            class = if let Some(id) = labels.find_class(&shape) {
                id
            } else {
                let id = labels.next_class(0).map_err(Unprepared::fault)?;
                effects.staged_labels.push(shape);
                id
            };
        }
        row.field_labels.insert(11, class);
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((relation, row));
        Ok((overlay, vec![], effects))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_that_waits_for_a_home_still_owes_the_events_it_holds() {
        let (instance, handler) = ([1; 32], HandlerId(7));
        let event = EventTarget {
            instance,
            handler: handler.0,
            owning_row: Some([2; 32]),
        };
        let homes = [([3; 32], 250)].into();
        // Whether the scan runs as a whole, or only for the events it was kept for.
        for retained in [None, Some(BTreeSet::new())] {
            let scan = |held: &[Vec<u8>]| {
                let mut scan = LocalScan {
                    inputs: Default::default(),
                    reader: false,
                    batch: 1,
                    writer: RuleWriter::ended(PrincipalId([4; 32])),
                    retained: retained.clone(),
                    resumed: Default::default(),
                    unfinished: Default::default(),
                    held: held.iter().cloned().collect(),
                    unseen: Default::default(),
                    deferred: Default::default(),
                    failed: Default::default(),
                    depth: 0,
                    again: false,
                    homes: Default::default(),
                    due: None,
                };
                scan.wait_for(&homes, instance, handler);
                scan
            };
            assert!(scan(&[event.encode()]).owes(), "{retained:?}");
            assert!(!scan(&[]).owes(), "{retained:?}");
        }
    }
}
