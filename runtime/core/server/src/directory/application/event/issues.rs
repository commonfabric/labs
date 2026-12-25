//! Evaluates the trigger queries of `once` and `agent` calls, each as the
//! principal that its events run as. Marker rows and handler writes share the
//! sequencer transaction.
use super::super::demand::Reader;
use super::*;
use crate::{
    directory::{
        catalog::{PendingRule, RuleCut},
        restore::{self, DeferredScan, Holder, IssueWriter},
        routing::{HeldBy, RuleWriter},
    },
    exec_core::reads_call,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    demand::Consumer,
    firing::{self, Allowance, HOP_LIMIT, Marker, Outcome, Passes, Used},
    issues::{self, Failure, Sent},
    outbox::idempotency_key,
};
use commonfabric_core_kernel::{FactoredLabel, LabelDictionary};
use commonfabric_core_store::schema::Value as Stored;
use commonfabric_core_verify::VerifiedPlan;
use std::{
    collections::{BTreeSet, btree_map::Entry},
    sync::Arc,
};

mod settled;
mod timed;
pub(in crate::directory::application) use settled::{RuleKey, Settled};

/// The identity, row, time, argument and label of each event, and the rows that failed,
/// in a form that does not depend on the dictionary that numbered the labels.
type Comparable = (
    Vec<(
        Id,
        Option<Id>,
        Option<i64>,
        Option<Stored>,
        Option<FactoredLabel>,
    )>,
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
        (e.marker, e.owner, e.at, value, label)
    };
    let events = sent.events.iter().map(event).collect();
    Ok((events, sent.failed.clone()))
}

/// What the space knows of the instances whose calls still have to be evaluated.
/// The store notes them, so it is lost with the space's memory without harm.
#[derive(Default)]
pub(in crate::directory) struct Unevaluated {
    /// Whether a turn follows that evaluates them.
    scheduled: bool,
    /// The instances with an event over its allowance: the count of changes
    /// that the last evaluation saw, and when the allowance renews. There is no
    /// time where this build refuses the plan. Then an upgrade of the instance
    /// or another build has it evaluated (LIFE-98).
    held: BTreeMap<[u8; 32], (i64, Option<u64>)>,
    /// Whether a call or an event waits for another build. The next start of the
    /// server then opens the space.
    pub(in crate::directory) refused: bool,
}

/// What asks again, once the rate allows it, for requests that a person's act
/// asked for.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Again {
    /// The scan with this ingress.
    Scan(u64),
    /// The rules that a change of this space causes. A later change of the space
    /// takes the place of the one before it.
    Rules(SpaceId),
}

/// The requests over the rate that people wait to ask for, by their names in every
/// freshness interval. Another evaluation can make one of them first (VIEW-90).
#[derive(Default)]
pub(in crate::directory) struct Asking(BTreeMap<Again, (PrincipalId, BTreeSet<[u8; 32]>)>);

impl Asking {
    fn set(&mut self, by: Again, person: PrincipalId, requests: BTreeSet<[u8; 32]>) {
        if requests.is_empty() {
            self.0.remove(&by);
        } else {
            self.0.insert(by, (person, requests));
        }
    }

    /// Who waits to ask for which of `requests`, which are given by name.
    pub(in crate::directory) fn of(
        &self,
        requests: &BTreeMap<[u8; 32], [u8; 32]>,
    ) -> Vec<(PrincipalId, BTreeSet<[u8; 32]>)> {
        let asked = |(person, asked): &(PrincipalId, BTreeSet<_>)| {
            let own = requests.iter().filter(|(name, _)| asked.contains(*name));
            (*person, own.map(|(_, request)| *request).collect())
        };
        self.0.values().map(asked).collect()
    }
}

/// What led to an evaluation.
#[derive(Clone, Copy)]
struct Chain<'a> {
    began: Began,
    /// The person whose own events the evaluation sends, unless nobody may start
    /// them now. After a time these are only the ones that its chain made due.
    person: Option<Person<'a>>,
}

#[derive(Default)]
struct LocalScan {
    /// The commit that caused the scan. A wake has none.
    batch: Option<u64>,
    /// The time by which a wake sends events, and their rules. The clock can
    /// have moved back since.
    time: Option<(i64, BTreeSet<u32>)>,
    retained: Option<DeferredScan>,
    /// Collects the runs that are due and the requests that they wait for. The
    /// evaluation then sends nothing.
    noting: Option<BTreeSet<[u8; 32]>>,
    /// What an earlier evaluation collected so. A time's chain leaves it to a
    /// person's change.
    before: BTreeSet<[u8; 32]>,
    /// The requests that a time's chain asks for again, because one was over
    /// the rate.
    requests: BTreeSet<[u8; 32]>,
    /// The requests over the rate that a person's act asks for.
    asking: BTreeSet<[u8; 32]>,
    deferred: BTreeSet<Vec<u8>>,
    unseen: BTreeSet<Vec<u8>>,
    failed: BTreeSet<u32>,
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
/// The scan of a chain that a time began, after its event or an answer.
const TIMED_SCAN: u32 = u32::MAX - 5;

fn scan_of((person, peer): Person<'_>) -> (PrincipalId, u32) {
    match RuleWriter::new(person, peer).session {
        Some(_) => (person, RESTRICTED_SCAN),
        None => (person, ISSUE_SCAN),
    }
}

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
        self.stage_issue_scan(source, scan_of(person), instance, plan, overlay)
    }

    /// As `stage_issues`, for an answer that a chain waited for. A chain that a
    /// time began does not start the runs that are due without the answer.
    pub(super) fn stage_answer(
        mut self,
        source: &QueuedEvent,
        began: Began,
        (instance, installed): ([u8; 32], &InstancePlan),
        overlay: &mut EventOverlay,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool)> {
        let plan = (&**installed.plan, installed.hash);
        let staged = if began.by_time {
            let before;
            (self, before) = self.note_due(began, (instance, installed), settings)?;
            self.stage_timed((source, began), instance, plan, before, overlay)?
        } else {
            self.stage_issue_scan(
                source,
                scan_of((began.person, None)),
                instance,
                plan,
                overlay,
            )?
        };
        Ok((self, staged))
    }

    /// Has the chain of `began` go on after the commit of `source`. The scan's
    /// record names what the chain leaves to a person's change. It is written
    /// before the commit, so it is there after a stop of the server.
    fn stage_timed(
        &mut self,
        (source, began): (&QueuedEvent, Began),
        instance: [u8; 32],
        plan: (&ExecutablePlan, PlanHash),
        before: BTreeSet<[u8; 32]>,
        overlay: &mut EventOverlay,
    ) -> HostResult<bool> {
        let scan = (began.person, TIMED_SCAN);
        if !self.stage_issue_scan(source, scan, instance, plan, overlay)? {
            return Ok(false);
        }
        if let Some(next) = overlay.rule_firings.last() {
            let record = DeferredScan {
                before,
                ..DeferredScan::new(RuleWriter::of_chain(began))
            };
            restore::defer_scan(self.core.store().path(), next.ingress, &record)?;
        }
        Ok(true)
    }

    /// The server's own session for the person of a time's chain.
    fn own_session(&mut self, instance: [u8; 32], person: PrincipalId) -> HostResult<Arc<Peer>> {
        match self.creator(instance)? {
            Some((creator, peer)) if creator == person => Ok(peer),
            _ => Peer::detached(person),
        }
    }

    /// Finds the `agent` calls that are due before a chain goes on that a time
    /// began. They wait for a person's change.
    fn note_due(
        mut self,
        began: Began,
        (instance, installed): ([u8; 32], &InstancePlan),
        settings: &CreationPolicy,
    ) -> HostResult<(Self, BTreeSet<[u8; 32]>)> {
        let actor = began.person;
        let agent =
            |rule: &RuleDef| matches!(rule.principal, RulePrincipal::Writer { agent, .. } if agent);
        if !installed.plan.rules.values().any(agent)
            || !self.core.role(actor).is_some_and(Role::can_write)
            || !reads_instance(
                &mut self.reader.borrow_mut(),
                Id::from_bytes(instance),
                actor,
            )?
        {
            return Ok((self, BTreeSet::new()));
        }
        let mut scan = LocalScan {
            noting: Some(BTreeSet::new()),
            ..Default::default()
        };
        let peer = self.own_session(instance, actor)?;
        let chain = Chain {
            began,
            person: Some((actor, Some(&peer))),
        };
        let local = (Some(&mut scan), None);
        self = (self.evaluate_issues(chain, (instance, installed), None, local, settings)?).0;
        Ok((self, scan.noting.unwrap_or_default()))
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
        self.stage_issue_scan(source, scan_of(person), instance, plan, overlay)
    }

    fn stage_issue_scan(
        &mut self,
        source: &QueuedEvent,
        (person, handler): (PrincipalId, u32),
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

    pub(in crate::directory) fn drain_issue_scan(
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
            if !matches!(target.handler, ISSUE_SCAN | RESTRICTED_SCAN | TIMED_SCAN) {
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
            // The record of a time's chain is there before its first run.
            let mut before = BTreeSet::new();
            let mut requests = BTreeSet::new();
            if let Some(scan) = &mut retained {
                before = std::mem::take(&mut scan.before);
                requests = std::mem::take(&mut scan.requests);
            }
            retained = retained.filter(|scan| scan.deadline != 0);
            if let Some(scan) = &retained
                && retry.is_none()
            {
                self.application
                    .issue_deadlines
                    .insert(ingress, scan.deadline);
                let (by, asked) = (Again::Scan(ingress), scan.asking.clone());
                self.application.asking.set(by, event.principal(), asked);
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
            let mut scan = LocalScan {
                batch: Some(batch),
                time: None,
                unseen: retained
                    .as_ref()
                    .map(|s| s.targets.clone())
                    .unwrap_or_default(),
                failed: retained
                    .as_ref()
                    .map(|s| s.failed.clone())
                    .unwrap_or_default(),
                retained,
                noting: None,
                before,
                requests,
                asking: Default::default(),
                deferred: Default::default(),
            };
            let hash = PlanHash(target.owning_row.ok_or("Missing issue plan")?);
            let key = commonfabric_core_ir::identity::Id::from_bytes(target.instance);
            let by_time = target.handler == TIMED_SCAN;
            let own;
            let (peer, writer) = if by_time {
                let began = Began {
                    person: actor,
                    by_time,
                };
                own = self.own_session(target.instance, actor)?;
                (Some(&*own), RuleWriter::of_chain(began))
            } else {
                let peer = peer.filter(|p| p.session.principal == actor && p.active());
                (peer, RuleWriter::new(actor, peer))
            };
            // A retry keeps the limits of the session that caused the scan, also
            // after that session has ended.
            let cause = scan.retained.as_ref().map(|scan| scan.writer.clone());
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
                && (target.handler != RESTRICTED_SCAN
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
                let chain = Chain {
                    began: Began {
                        person: actor,
                        by_time,
                    },
                    person: admitted.then_some((actor, peer)),
                };
                (self, fired, deferred) = self.evaluate_issues(
                    chain,
                    (target.instance, &installed),
                    None,
                    (Some(&mut scan), None),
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
                    let (by, asked) = (Again::Scan(ingress), scan.asking.clone());
                    self.application.asking.set(by, actor, asked);
                    restore::defer_scan(
                        self.core.store().path(),
                        ingress,
                        &DeferredScan {
                            writer,
                            deadline,
                            targets: scan.deferred,
                            failed: scan.failed,
                            before: scan.before,
                            requests: scan.requests,
                            asking: scan.asking,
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
                    if retry.is_some() {
                        self.application.response_writer = cause;
                    }
                    self.publish_response(target.instance)?;
                    if retry.is_some() {
                        self.application.response_writer = None;
                    }
                }
                if deferred.is_some() {
                    continue;
                }
            }
            // A refusal settles the scan but cannot establish withdrawal.
            // Keep what runs as a person pinned to the triggering event.
            if self.core.store().holds_issues(batch)? {
                let holder = Holder::Batch(batch, target.instance);
                restore::release_creator_issues(self.core.store().path(), holder)?;
            }
            self.application.issue_deadlines.remove(&ingress);
            let by = Again::Scan(ingress);
            self.application.asking.set(by, actor, BTreeSet::new());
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
    /// An instance of the space runs a plan that this build refuses (LIFE-98).
    /// `pinned` says that events of the rule wait in the store of its space.
    Reopened {
        pinned: bool,
    },
}

/// A change of another space, for which rules run here.
struct Remote<'a> {
    cause: i64,
    /// The space that has changed.
    source: SpaceId,
    /// The spaces whose turns this evaluation has.
    held: &'a BTreeSet<SpaceId>,
    /// The other spaces that the rules have to read and that had no turn to
    /// give. The rules that need them have not run.
    busy: &'a mut BTreeSet<SpaceId>,
    /// The requests over the rate that a person's change asks for.
    asking: &'a mut BTreeSet<[u8; 32]>,
}

impl Live {
    /// Sends the events in the space scope that a change in another space
    /// causes. They run as the creators of their instances (VIEW-90). The caller
    /// has the turns of `held`. If a rule or its handler has to read another
    /// space that has no turn to give, the rule waits, and the result names the
    /// space (VIEW-95).
    pub(in crate::directory) fn fire_space_issues(
        mut self,
        cause: &PendingRule,
        peer: Option<&Peer>,
        current: bool,
        held: &BTreeSet<SpaceId>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<RuleRetry>, BTreeSet<SpaceId>)> {
        let writer = &cause.writer;
        let actor = writer.actor;
        // The rows can hold a later change, which is not this person's.
        let admitted = current
            && self.core.role(actor).is_some_and(Role::can_write)
            && (writer.session.is_none() || peer.is_some())
            && peer.is_none_or(|p| {
                p.access(&self).is_some_and(Role::can_write) && p.verified.live(now()).is_ok()
            });
        let mut retry = None;
        let mut unrun = !current;
        let mut waiting = BTreeSet::new();
        let mut busy = BTreeSet::new();
        let mut asking = BTreeSet::new();
        for instance in self.core.rule_instances().collect::<Vec<_>>() {
            let id = instance.instance_id;
            let Some(row) = self.reader.borrow_mut().read(|s| s.instance(id))? else {
                continue;
            };
            let installed = self.installed_plan(id, row.plan)?;
            let readable = self.reads_instance(id, actor)?;
            // What was due in this space before a time in the other is not known.
            let person = (admitted && readable && !writer.by_time).then_some((actor, peer));
            let mut fires = |plan: &ExecutablePlan| {
                let personal = runs(plan, true, |scope| scope == Scope::PerSpace);
                unrun |= personal && !admitted;
                personal && person.is_some() || runs(plan, false, |_| true)
            };
            let installed = match installed {
                Delayed::Ready(installed) => installed,
                Delayed::Refused => {
                    let plan = self.core.executable_bytes(row.plan)?;
                    let plan = plan.and_then(|bytes| declared(row.plan, &bytes));
                    if plan.is_none_or(|plan| fires(&plan)) {
                        waiting.insert(*id.as_bytes());
                    }
                    continue;
                }
                Delayed::Gone => continue,
            };
            if !fires(&installed.plan) {
                continue;
            }
            let target = *id.as_bytes();
            let changed;
            let deferred;
            (self, changed, deferred) = self.evaluate_issues(
                Chain {
                    began: Began {
                        person: actor,
                        by_time: writer.by_time,
                    },
                    person,
                },
                (target, &installed),
                None,
                (
                    None,
                    Some(Remote {
                        cause: cause.id,
                        source: cause.cut.source,
                        held,
                        busy: &mut busy,
                        asking: &mut asking,
                    }),
                ),
                settings,
            )?;
            retry = retry.into_iter().chain(deferred).min();
            if changed {
                self.publish_response(target)?;
            }
        }
        // Nothing else ends what the last person's change waits for.
        if current && !writer.by_time {
            let by = Again::Rules(cause.cut.source);
            self.application.asking.set(by, actor, asking);
        }
        if let Some(at) = retry {
            return Ok((self, Some(RuleRetry::At(at)), busy));
        }
        if !busy.is_empty() {
            return Ok((self, None, busy));
        }
        if !self.core.store().queued_issues(cause.id)?.is_empty() {
            let holder = Holder::Cause(cause.id);
            restore::release_creator_issues(self.core.store().path(), holder)?;
        }
        // A newer projection may have withdrawn a deferred candidate. One of
        // an instance that did not run stays.
        let remaining = self.core.store().queued_issues(cause.id)?.into_iter();
        let (kept, mut withdrawn): (Vec<_>, Vec<_>) =
            remaining.partition(|target| waiting.contains(&target.instance));
        if unrun && kept.is_empty() && withdrawn.is_empty() {
            withdrawn.push(EventTarget {
                instance: self.instance,
                handler: ISSUE_SCAN,
                owning_row: None,
            });
        }
        self = self.refuse_issues(cause, withdrawn, settings)?;
        let retry = (!waiting.is_empty()).then_some(RuleRetry::Reopened {
            pinned: !kept.is_empty(),
        });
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
                && (*space == remote.source || directory.admit_local(*space).is_ok())
        });
        let waiting = !waits.is_empty();
        remote.busy.append(&mut waits);
        waiting
    }

    /// Records refusals for the person who made the change. A rule that waits
    /// for a plan is evaluated many times, so the refusal of a rule as a whole,
    /// which has no owning row, has a key that names the change.
    fn refuse_issues(
        mut self,
        cause: &PendingRule,
        targets: Vec<EventTarget>,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let writer = &cause.writer;
        let actor = writer.actor;
        let RuleCut {
            source,
            generation,
            position,
        } = cause.cut;
        let numbers = [generation, position].map(u64::to_le_bytes).concat();
        let change = commonfabric_core_ir::bundle::content_hash(&[&source[..], &numbers].concat());
        for target in targets {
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
    /// `peer`, and publishes what they changed. Returns whether they changed
    /// anything, and when the next event over its allowance may be sent.
    pub(in crate::directory) fn fire_read_issues(
        self,
        peer: &Peer,
        (instance, installed, view): ([u8; 32], &InstancePlan, ViewId),
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        // A refusal would be recorded, and the person could write later.
        if !peer.access(&self).is_some_and(Role::can_write) {
            return Ok((self, false, None));
        }
        let actor = peer.session.principal;
        let (mut live, changed, held) = self.evaluate_issues(
            Chain {
                began: Began {
                    person: actor,
                    by_time: false,
                },
                person: Some((actor, Some(peer))),
            },
            (instance, installed),
            Some(view),
            (None, None),
            settings,
        )?;
        if changed {
            live.publish_response(instance)?;
        }
        Ok((live, changed, held))
    }

    /// Returns when to evaluate the instances that were made or changed by
    /// something else than their own events, if there are any.
    pub(in crate::directory) fn instances_due(&self) -> HostResult<Option<u64>> {
        let store = self.core.store();
        if !store.has_unevaluated()? {
            return Ok(None);
        }
        let held = &self.application.unevaluated.held;
        let notes = store.unevaluated_instances()?.into_iter();
        Ok(notes
            .filter_map(|(id, changes)| match held.get(&id) {
                Some((seen, at)) if *seen == changes => *at,
                _ => Some(now()),
            })
            .min())
    }

    /// Has the calls of those instances evaluated in a turn that follows this one.
    pub(in crate::directory) fn start_instances(&mut self) -> HostResult<()> {
        if self.application.unevaluated.scheduled
            || self.instances_due()?.is_none_or(|at| at > now())
        {
            return Ok(());
        }
        // Without a runtime for the tasks, the space is woken again for this.
        if let Some(directory) = self.application.directory.upgrade()
            && tokio::runtime::Handle::try_current().is_ok()
        {
            self.application.unevaluated.scheduled = true;
            let space = self.core.space_id();
            directory.schedule_issue(space, HeldBy::Instances, now(), Default::default());
        }
        Ok(())
    }

    /// Evaluates the calls of those instances, or of a portion of them. No
    /// person's act starts this, so a call that runs as a person waits for one.
    /// Returns when to go on with those where the allowance of a rule was used up.
    pub(in crate::directory) fn evaluate_instances(
        mut self,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<u64>)> {
        // A change of the members can note many instances.
        const PORTION: usize = 32;
        let time = now();
        let unevaluated = &mut self.application.unevaluated;
        unevaluated.scheduled = false;
        let waits = |(id, changes): &([u8; 32], i64)| {
            let held = unevaluated.held.get(id);
            held.is_some_and(|(seen, at)| seen == changes && at.is_none_or(|at| at > time))
        };
        let mut notes = self.core.store().unevaluated_instances()?;
        notes.retain(|note| !waits(note));
        notes.truncate(PORTION);
        let mut done = Vec::new();
        let mut next = None;
        for (instance, changes) in notes {
            let id = Id::from_bytes(instance);
            let row = self.reader.borrow_mut().read(|s| s.instance(id))?;
            let installed = match row {
                Some(row) => self.installed_plan(id, row.plan)?,
                None => Delayed::Gone,
            };
            if matches!(installed, Delayed::Refused) {
                let unevaluated = &mut self.application.unevaluated;
                unevaluated.held.insert(instance, (changes, None));
                unevaluated.refused = true;
                continue;
            }
            let installed = installed.ready();
            let mut retry = None;
            if let Some(installed) = installed {
                let changed;
                let place = (instance, &installed);
                let began = self.began_by_time(instance, None);
                let chain = Chain {
                    began,
                    person: None,
                };
                (self, changed, retry) =
                    self.evaluate_issues(chain, place, None, (None, None), settings)?;
                if changed {
                    self.publish_unasked(instance, chain.began)?;
                }
            }
            let held = &mut self.application.unevaluated.held;
            match retry {
                Some(at) => {
                    held.insert(instance, (changes, Some(at)));
                }
                None => {
                    held.remove(&instance);
                    done.push((instance, changes));
                }
            }
            next = next.into_iter().chain(retry).min();
        }
        if !done.is_empty() {
            self = self.change_store(settings, |store| Ok(store.evaluated_instances(&done)?))?;
            // A person can have the access again that an event of theirs needs.
            let time = self.issue_time();
            let overdue = self.core.store().events_due_by(time)?;
            if overdue.iter().any(|due| due.user.is_some())
                && let Some(directory) = self.application.directory.upgrade()
            {
                directory.wake_by(self.core.space_id(), time)?;
            }
        }
        Ok((self, next))
    }

    /// A chain that no act of a person began. Its events run as `person`, or as
    /// the creator of the instance.
    fn began_by_time(&self, instance: [u8; 32], person: Option<PrincipalId>) -> Began {
        let creator = self.core.instance_creator(Id::from_bytes(instance));
        Began {
            person: person.or(creator).unwrap_or(PrincipalId(instance)),
            by_time: true,
        }
    }

    /// Publishes what an event of such a chain changed.
    fn publish_unasked(&mut self, instance: [u8; 32], began: Began) -> HostResult<()> {
        self.application.response_writer = Some(RuleWriter::of_chain(began));
        self.publish_response(instance)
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

    /// The rows that the trigger query of `rule` reads, and what it sends. `whole`
    /// loads all rows of the instance.
    fn rule_events(
        &self,
        verified: &VerifiedPlan<'_>,
        peer: Option<&Peer>,
        actor: PrincipalId,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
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
            &mut projected.labels,
        );
        Some((projected, sent))
    }

    /// The time by which events are due, in milliseconds since the start of
    /// 1970.
    fn issue_time(&self) -> i64 {
        #[cfg(test)]
        if let Some(at) = self.application.issue_time {
            return at as i64;
        }
        now() as i64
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

    /// Evaluates the trigger queries and sends the events that have no marker.
    fn evaluate_issues(
        mut self,
        Chain { began, person }: Chain<'_>,
        (instance, installed): ([u8; 32], &InstancePlan),
        view: Option<ViewId>,
        (mut local, mut remote): (Option<&mut LocalScan>, Option<Remote<'_>>),
        settings: &CreationPolicy,
    ) -> HostResult<(Self, bool, Option<u64>)> {
        let source = local.as_ref().and_then(|scan| scan.batch);
        let time = local.as_ref().and_then(|scan| scan.time.as_ref());
        let due_by = time.map(|time| time.0);
        // Whether a time, or a change of the instance itself, asked for this.
        let unasked = due_by.is_some() || began.by_time && local.is_none() && remote.is_none();
        let clock = |live: &Self| due_by.map_or(live.issue_time(), |by| by.max(live.issue_time()));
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
        let mut passes = match (checking_withdrawal, due_by) {
            (true, Some(_)) => Passes::at_time(plan),
            (true, None) => Passes::retry(plan),
            _ => Passes::new(plan),
        };
        let noting = local.as_ref().is_some_and(|scan| scan.noting.is_some());
        let mut before = local
            .as_ref()
            .map(|scan| scan.before.clone())
            .unwrap_or_default();
        // The first event that is sent at its time stages the scan in which its
        // chain goes on.
        let mut staged = false;
        loop {
            for (&id, rule) in &plan.rules {
                let RulePrincipal::Writer { scope, agent, .. } = rule.principal else {
                    continue;
                };
                if noting && !agent {
                    continue;
                }
                if let Some(scan) = &local
                    && let Some((_, rules)) = &scan.time
                    && !rules.contains(&id.0)
                {
                    continue;
                }
                if view.is_none() && local.is_none() && scope != Scope::PerSpace {
                    continue;
                }
                if view.is_some_and(|v| scope != Scope::PerUser || !reads_call(plan, v, id)) {
                    continue;
                }
                // The period of the time that has come, and what it was due at.
                let mut period = None;
                if matches!(rule.trigger, RuleTrigger::Schedule { .. }) {
                    let place = (instance, id);
                    let time = clock(&self);
                    (self, period) = self.period_due(place, rule, time, settings)?;
                    if period.is_none() {
                        continue;
                    }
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
                // A retry owes the events that it was kept for.
                let settled = if checking_withdrawal || period.is_some() {
                    None
                } else {
                    self.rule_settled((instance, installed), id, actor, &mut batches)?
                };
                let failed = |live: &mut Self,
                              local: &mut Option<&mut LocalScan>,
                              cause: &dyn std::fmt::Display| {
                    live.report_trigger(instance, installed, id, (actor, full), cause, false);
                    if let Some(scan) = local {
                        scan.failed.insert(id.0);
                    }
                };
                if let Some(outcome) = settled
                    && !crate::exec_core::cursor::check_loads()
                {
                    if let Err(failure) = outcome {
                        failed(&mut self, &mut local, &failure);
                    }
                    continue;
                }
                let cut = self.cut()?;
                // A durable target names the handler. Every writer rule sharing
                // it must complete on every pass to establish withdrawal.
                let attempt = checking_withdrawal.then(|| {
                    let count = incomplete.entry(rule.handler).or_insert(0usize);
                    *count += 1;
                    count
                });
                let time = now() / 1000;
                let outer = self.application.busy_sources.take();
                let rows = binding::Reader::with_snapshot(&self.reader, time, || {
                    let place = (instance, installed);
                    let evaluate =
                        |whole| self.rule_events(&verified, peer, actor, place, id, whole);
                    let rows = evaluate(false);
                    if crate::exec_core::cursor::check_loads() {
                        let [some, all] = [&rows, &evaluate(true)].map(|rows| {
                            let (projected, sent) = rows.as_ref()?;
                            Some(comparable(plan, id, sent, &projected.labels))
                        });
                        assert_eq!(some, all, "CF_CHECK_LOADS: events of rule {id:?}");
                    }
                    rows
                })?;
                let busy = self.application.busy_sources.replace(outer);
                if let Some(remote) = &mut remote
                    && self.waits(remote, &busy)
                {
                    continue;
                }
                if unasked && let Some(at) = self.after_busy(&busy) {
                    retry = retry.into_iter().chain([at as u64]).min();
                    continue;
                }
                self.application.busy_sources.get_mut().extend(busy);
                let Some((mut projected, sent)) = rows else {
                    let cause = if full {
                        "the rows could not be loaded for the principal it runs as"
                    } else {
                        "the rows could not be loaded without the person's own session"
                    };
                    failed(&mut self, &mut local, &cause);
                    if period.is_some() {
                        let time = clock(&self);
                        self = self.next_period((instance, id), time, settings)?;
                    }
                    continue;
                };
                let requests = projected.requests.take();
                let mut waiting = BTreeSet::new();
                if let Some(requests) = &requests {
                    if agent && began.by_time {
                        // A retry starts with a pass that only finds what is due.
                        if noting || passes.depth() == 0 {
                            let own = local.as_ref().map(|scan| &scan.requests);
                            let other = |id: &[u8; 32]| own.is_none_or(|own| !own.contains(id));
                            before.extend(requests.waiting().into_iter().filter(other));
                        }
                        requests.leave(&before);
                    }
                    waiting = requests.waiting();
                    let sent = requests.take_waiting();
                    restore::record_causes(self.core.store(), &sent, began)?;
                }
                let Sent {
                    events,
                    failed: rows,
                } = match sent {
                    Ok(sent) => sent,
                    Err(failure) if period.is_some() => {
                        if failure != Failure::Waiting {
                            failed(&mut self, &mut local, &failure);
                        }
                        let time = clock(&self);
                        self = self.next_period((instance, id), time, settings)?;
                        continue;
                    }
                    Err(Failure::Waiting) => continue,
                    Err(failure) => {
                        failed(&mut self, &mut local, &failure);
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
                    changed |= sent;
                    if held.is_some() {
                        let space = &self.application.identity;
                        let asked = missing.iter().map(|request| request.name(space));
                        match (&mut local, &mut remote) {
                            (Some(scan), _) if !began.by_time => scan.asking.extend(asked),
                            (Some(scan), _) if agent => scan.requests.extend(waiting),
                            (None, Some(remote)) if !began.by_time => remote.asking.extend(asked),
                            _ => {}
                        }
                    }
                    retry = retry.into_iter().chain(held).min();
                }
                let relation = RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(id.0),
                };
                let by = clock(&self);
                let time = self.application.sequencing.event_time(self.core.store())?;
                #[cfg(test)]
                let time = self.application.issue_time.map_or(time, |at| at as i64);
                let allowance = Allowance::at(&rule.budget, time);
                // VIEW-69 charges independent intervals for each trigger
                // class. Refused events consume the same allowance.
                let mut usage = allowance.usage(id, &projected.world, &projected.labels)?;
                // Another person's evaluation may miss events of the creator, and
                // a restricted session those that its limits hide.
                let returned = (!runner.stopped && full).then(|| {
                    events
                        .iter()
                        .map(|event| *event.marker.as_bytes())
                        .collect()
                });
                let failed = rows.iter().map(|(row, _)| *row.as_bytes()).collect();
                let mut unmarked = Vec::new();
                // Whether a later evaluation still has to send an event.
                let mut left = false;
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
                    let mut excluded = false;
                    if let Some(scan) = local.as_mut()
                        && let Some(retained) = &scan.retained
                    {
                        let key = target.encode();
                        let held = retained.targets.contains(&key);
                        excluded = passes.excludes(marker, held)
                            || !held && retained.failed.contains(&id.0);
                        // What the retry sent can change an event that waits.
                        if excluded && event.at.is_none() {
                            left = true;
                            continue;
                        }
                        if !excluded {
                            scan.unseen.remove(&key);
                        }
                    }
                    if period.is_none()
                        && (self.reader.borrow_mut())
                            .read(|s| s.get(relation, &marker))?
                            .is_some()
                    {
                        continue;
                    }
                    if noting {
                        before.insert(marker);
                        continue;
                    }
                    if agent && before.contains(&marker) {
                        left = true;
                        continue;
                    }
                    // RULING-PENDING(IDENT-26) Account for the same floor on
                    // the trigger, the marker and the handler invocation.
                    if let Some(floor) = peer.and_then(|p| p.verified.write_bound()) {
                        let bound = projected.labels.intern(floor)?;
                        arg.label = projected.labels.join_ids(&arg.label, &bound)?;
                    }
                    let shape = projected.labels.resolve(&arg.label)?.clone();
                    unmarked.push(timed::Unsent {
                        target,
                        marker,
                        owner: event.owner,
                        at: event.at,
                        excluded,
                        arg,
                        shape,
                    });
                }
                if period.is_none() {
                    let found = timed::Found {
                        place: (instance, installed),
                        rule: id,
                        person: firing::personal(&rule.principal).then_some(actor),
                        returned,
                        failed,
                        time: by,
                    };
                    let labels = &mut projected.labels;
                    (self, unmarked) = self.wait_for_time(found, unmarked, labels, settings)?;
                }
                assert!(
                    settled.is_none() || unmarked.is_empty(),
                    "CF_CHECK_LOADS: {id:?} was settled with an event to send"
                );
                if unmarked.is_empty() {
                    if period.is_some() {
                        if !left {
                            self = self.next_period((instance, id), by, settings)?;
                        }
                    } else if settles && !checking_withdrawal {
                        let rule = (instance, installed);
                        self.settle_rule(rule, id, actor, (cut, Ok(())), &projected)?;
                    }
                    continue;
                }
                // Any evaluation may send the event of a period, whose time says
                // whether it was sent.
                let creator = !firing::personal(&rule.principal);
                let writers = match period {
                    Some(_) => vec![(IssueWriter::new(&writer, 1, creator), true)],
                    None => crate::directory::restore::issue_writers(
                        self.core.store().path(),
                        source,
                        remote.as_ref().map(|remote| remote.cause),
                        (&writer, passes.depth(), creator),
                        unmarked.iter().map(|event| event.target),
                    )?,
                };
                for (event, (pinned, owns)) in unmarked.into_iter().zip(writers) {
                    let timed::Unsent {
                        target,
                        marker,
                        owner: row_owner,
                        arg,
                        shape,
                        ..
                    } = event;
                    if !owns || firing::personal(&rule.principal) && !pinned.is(&writer) {
                        left = true;
                        continue;
                    }
                    let depth = pinned.depth.max(1);
                    if passes.leaves(depth) {
                        left = true;
                        // An event of an earlier pass can still withdraw it.
                        if let Some(scan) = local.as_mut()
                            && let Some(retained) = &scan.retained
                            && let Some(key) = retained.targets.get(&target.encode())
                        {
                            scan.unseen.insert(key.clone());
                        }
                        continue;
                    }
                    let used = usage.entry(shape.clone()).or_default();
                    if !allowance.permits(*used) {
                        left = true;
                        if period.is_some() {
                            if let Some(directory) = self.application.directory.upgrade() {
                                let at = allowance.renews_at().try_into()?;
                                directory.wake_by(self.core.space_id(), at)?;
                            }
                            continue;
                        }
                        // The cause owns this key until a later interval or refusal.
                        if let Some(scan) = local.as_mut() {
                            scan.deferred.insert(target.encode());
                        }
                        retry = retry.into_iter().chain([allowance.renews_at()]).min();
                        continue;
                    }
                    // A refused commit leaves no marker. A second pass records
                    // the refusal, so the call reads as an error (LANG-136).
                    let mut refused = None;
                    let user = did(&actor.0);
                    // Each time of a period admits an event once.
                    let key = period.map_or(marker, |at| timed::retry_key(marker, at));
                    loop {
                        self = self.with_ingress()?;
                        let first = refused.is_none();
                        let entry = match self.application.reserved()?.admit(
                            actor,
                            target,
                            first.then(|| key.to_vec()),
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
                        let queued = entry.queue(installed.hash.0, vec![], None, time, key);
                        let reviewed = plan.handlers[&rule.handler]
                            .exported_verb
                            .is_some_and(|verb| settings.reviews(installed.hash, verb));
                        let mut observed = shape.clone();
                        let outer = self.application.busy_sources.take();
                        let prepared = if let Some((reason, label)) = &refused {
                            observed = label.clone();
                            Err(*reason)
                        } else if runner.stopped {
                            // Everyone who reads the space may read its member
                            // list, so the error needs no label for that.
                            Err(ReasonClass::Policy)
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
                        let busy = self.application.busy_sources.replace(outer);
                        if let Some(remote) = &mut remote
                            && self.waits(remote, &busy)
                        {
                            self.application.reserved()?.release(&entry);
                            let store = self.core.store();
                            restore::unpin_issue(store.path(), remote.cause, target)?;
                            *used -= 1;
                            left = true;
                            break;
                        }
                        if unasked
                            && first
                            && let Some(at) = self.after_busy(&busy)
                        {
                            self.application.reserved()?.release(&entry);
                            retry = retry.into_iter().chain([at as u64]).min();
                            *used -= 1;
                            left = true;
                            break;
                        }
                        self.application.busy_sources.get_mut().extend(busy);
                        let mut next = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        if let Some(scan) = local.as_ref().filter(|s| s.time.is_some() && !staged) {
                            let plan = (&***plan, installed.hash);
                            let before = scan.before.clone();
                            self.stage_timed((&queued, began), instance, plan, before, &mut next)?;
                        }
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
                        prepared.0.rule_firings.append(&mut next.rule_firings);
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
                        let applied = report.outcomes.iter().any(|(_, o)| o.applied());
                        if applied {
                            crate::directory::restore::materialized_issue(store.path(), target)?;
                        }
                        staged |= applied;
                        self.application.pending |= !report.outbox.is_empty();
                        // A refusal counts, because the event of another call
                        // can depend on the error.
                        if !report.changed.is_empty() {
                            passes.fired();
                            changed = true;
                        }
                        let mut store = Self::install_batch(
                            &mut self.engine,
                            &mut self.application,
                            store,
                            &report,
                        )?;
                        self.application.replenish(&mut store)?;
                        self.core = SpaceInstance::open(store, settings.sender_role)?;
                        settings.configure(&mut self.core);
                        if applied || !first {
                            break;
                        }
                        let reason = report.outcomes.iter().find_map(|(_, o)| refusal(o));
                        refused = Some((reason.unwrap_or(ReasonClass::Policy), observed));
                    }
                }
                if period.is_some() && !left {
                    self = self.next_period((instance, id), by, settings)?;
                }
            }
            if !passes.advance() {
                break;
            }
        }
        if noting && let Some(scan) = local.as_mut() {
            scan.noting = Some(before);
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
    /// on redelivery so a delayed wake cannot revive a completed request.
    pub(in crate::directory) fn notices(&self) -> HostResult<Vec<Notice>> {
        use crate::directory::system::REQUESTS;
        let relation = crate::connectors::requests();
        let fields = &REQUESTS.compiled.updated_lock.fields[&relation.relation.0].active;
        let mut reader = self.reader.borrow_mut();
        let mut notices = vec![];
        for pending in reader.read(pending_internal)? {
            let e = pending.event;
            let target = e.target();
            if !matches!(
                target.handler,
                crate::connectors::NOTICE | crate::connectors::CANCEL_NOTICE
            ) || self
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
        Ok(notices)
    }

    pub(in crate::directory) fn acknowledge_notice(
        mut self,
        notice: &Notice,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        if !self
            .reader
            .borrow_mut()
            .read(pending_internal)?
            .iter()
            .any(|record| {
                record.event.ingress() == notice.ingress
                    && record.causing_batch == Some(notice.batch)
            })
        {
            return Ok(self);
        }
        let mut store = self.core.into_store()?;
        store.write(|w| {
            commonfabric_core_store::events::complete_internal(
                w,
                notice.ingress,
                notice.batch,
                b"delivered",
            )
        })?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        Ok(self)
    }

    pub(in crate::directory) fn announce(
        mut self,
        n: &Notice,
        delivered: &mut bool,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        use crate::{auth::hex, directory::system::HOME_ROOT};
        let actor = PrincipalId(n.requester);
        if !self.core.role(actor).is_some_and(Role::is_owner) {
            return Ok(self);
        }
        let Some(root) = self.reader.borrow_mut().read(|s| s.root_instance())? else {
            return Ok(self);
        };
        if root.plan != HOME_ROOT.hash() {
            return Ok(self);
        }
        let Some(installed) = self.installation(root.id, actor, root.plan)? else {
            return Ok(self);
        };
        self = self.prepare_actor(actor, *root.id.as_bytes(), &installed, settings)?;
        let verb = HOME_ROOT.verb("announceAgent");
        let handler = installed.plan.interface.verbs[&VerbId(verb)].handler;
        let target = EventTarget {
            instance: *root.id.as_bytes(),
            handler: verb,
            owning_row: None,
        };
        let fields = &HOME_ROOT.compiled.updated_lock.verb_fields()[&verb];
        let mut values = BTreeMap::new();
        for (name, text) in [
            ("queue", hex(&n.queue)),
            ("requestId", hex(&n.request)),
            ("space", did(&n.source)),
            ("status", n.status.clone()),
        ] {
            let slot = fields
                .iter()
                .position(|f| f == name)
                .ok_or("Missing notice field")?;
            values.insert(slot as u32, text);
        }
        self = self.with_ingress()?;
        let time = self.application.sequencing.event_time(self.core.store())?;
        let retry = commonfabric_core_ir::bundle::content_hash(
            &[n.source.as_slice(), &n.request, &n.ingress.to_be_bytes()].concat(),
        );
        let Some(Admission::New(entry)) = self.application.reserved()?.admit(
            actor,
            target,
            Some(retry.to_vec()),
            now() as i64,
            now() as i64,
        )?
        else {
            return Ok(self);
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
        let prepared = match prepared {
            Ok(value) if value.0.commit_decision.applied() => value,
            _ => {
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
        let store = Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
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
