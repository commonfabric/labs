//! Executes directory instances at the space writer's durable prefix. Only
//! checked projections and durable receipts cross the socket boundary.

mod compose;
#[cfg(feature = "measure")]
pub use compose::COMPOSITIONS;
pub use compose::Child;
pub(in crate::directory) use compose::{Attempt, Blocked, Ended};
pub(crate) use compose::{
    Program, Trail, passed_on, unavailable_instance, unavailable_member, unavailable_members,
    unavailable_query,
};
pub use inputs::attach;
mod context;
mod demand;
pub(crate) use demand::{Askers, Missing, Requests};
pub(crate) mod inputs;
mod layout;
mod pattern;
pub(super) use context::Edits;
mod event;
pub(super) use event::calls::{Answer, Delivered, Delivery, SentCalls};
pub(crate) mod exports;
mod member;
pub(crate) mod owner_readers;
pub(super) use member::Members;
mod root;
pub(super) use root::event_reads_home;
mod selected;
use selected::{Selected, Wanted};
mod subscription;
pub(super) mod unanswered;
use crate::exec_core::cursor;
pub(crate) use cursor::prediction_windows;

pub(super) mod bindings;
mod windows;
pub(super) use windows::Action as TemplateAction;
pub(crate) use windows::review_path;

pub(super) use bindings::{Ui, append_delta, combine_deliveries, outside_url};

use super::{CreationPolicy, Peer, create::Live, views::InstancePlan};
use crate::queue::journal;
use crate::{
    HostResult,
    auth::did,
    connectors::OutboxDispatcher,
    exec_core::{
        ExecSpaceCore, Receipts,
        holds::{Holds, MAX_ROWS, WholeRows},
    },
    lifecycle::now,
    plans::verified::{PlanAsset, SpacePlans},
    protocol::Positions,
};
pub(crate) use bindings::{Controls, Waiting, checked_controls, portable, resumed_controls};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    World,
    client::{self, BrowserPolicy, BrowserSession, ConfirmedRow},
    roles::SpaceRoles,
    space_instance::SpaceInstance,
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{FactoredLabel, Label, LabelDictionary, ReadLimit};
use commonfabric_core_store::events::{AdmissionConfig, IngressReservations, ReadAdmission};
use commonfabric_core_store::{
    binding::{Copied, Refused, Row, Store},
    instances::{Binding, Source},
    labels::LabelStore,
    schema::RelationKey,
    sequencer::{EventOverlay, RowKey, SpacePositions},
};
use commonfabric_core_verify::VerifiedPlan;
pub(super) use event::{ISSUE_SCANS, RuleKey, RuleRetry, Setter};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
pub(super) use subscription::Subscription;
pub(crate) use subscription::delivered_file;
pub(super) use subscription::{Fanout, Preview, Released};

pub(crate) use crate::exec_core::columns::SessionValues;

/// A rule of an instance, the principal it runs as, and whether that
/// principal's own session ran it. Work without that session can load less.
pub(super) type RuleRun = (
    [u8; 32],
    RuleId,
    commonfabric_core_store::events::PrincipalId,
    bool,
);

/// The way from a space to its directory and so to all other spaces. A copy of
/// the space has none: it notes that its read asked, because the read can have
/// taken the refusal for something that is not there.
#[derive(Clone, Default)]
pub(in crate::directory) struct Reach {
    shared: std::sync::Weak<super::create::Shared>,
    copied: Option<Copied>,
}

/// The server's own session for the creator of instances, and what their rules
/// read. It has no subscription that says so.
pub(super) struct Creator {
    peer: Arc<Peer>,
    /// The handles of the instances of other spaces that each rule of an
    /// instance last read.
    reads: BTreeMap<[u8; 32], BTreeMap<RuleId, std::collections::BTreeSet<Id>>>,
}

impl Creator {
    pub(super) fn forget_reads(&mut self) {
        self.reads.clear();
    }
}

impl Reach {
    pub fn new(shared: std::sync::Weak<super::create::Shared>) -> Self {
        Self {
            shared,
            copied: None,
        }
    }

    pub fn upgrade(&self) -> Option<Arc<super::create::Shared>> {
        if let Some(copied) = &self.copied {
            copied.refuse(Refused::Missing("another space"));
            return None;
        }
        self.shared.upgrade()
    }

    pub fn downgrade(&self) -> std::sync::Weak<super::create::Shared> {
        self.shared.clone()
    }

    /// Whether a server runs the space. A copy answers like the space.
    fn is_served(&self) -> bool {
        self.shared.strong_count() > 0
    }
}

/// What a read records about the other spaces it asks for. The reads of one
/// turn share the notes of their space, so that each uses what an earlier one
/// found.
#[derive(Default)]
pub(super) struct ReadNotes {
    /// The turns of other spaces that a read can use.
    pub sources: RefCell<BTreeMap<super::SpaceId, super::create::Turn>>,
    /// The source turns shared by a selected read and its complete check.
    checked_sources: RefCell<Option<compose::Comparison>>,
    /// The cut at which each other space was read.
    pub observed: RefCell<BTreeMap<super::SpaceId, compose::Observation>>,
    /// The instances of other spaces that were read. They stay for later turns
    /// as long as a view depends on them and they are current.
    pub foreign: RefCell<compose::ForeignReads>,
    /// The spaces that were asked for.
    pub remote_dependencies: RefCell<std::collections::BTreeSet<super::SpaceId>>,
    /// While a page is computed, what was read for the instances on it that
    /// failed. A change there can repair them.
    failed_reads: RefCell<Option<std::collections::BTreeSet<super::SpaceId>>>,
    /// The spaces that could not be read, and the blocked providers.
    pub busy_sources: RefCell<std::collections::BTreeSet<super::SpaceId>>,
    /// The providers that a space behind them blocked for the current reads.
    pub blocked: RefCell<BTreeMap<super::SpaceId, Blocked>>,
    /// The spaces whose turns the callers of the current read hold,
    /// outermost first. Empty while this space reads for itself.
    pub held: RefCell<Vec<super::SpaceId>>,
    /// The images the current read has consulted.
    pub remote: RefCell<super::remote::Pass>,
    /// The edges the current read did not complete, because of `held` or
    /// because the provider failed. Its result cannot answer another read.
    pub cuts: RefCell<std::collections::BTreeSet<super::SpaceId>>,
}

impl ReadNotes {
    /// Records what a failed projection has read.
    fn failed(&self, read: std::collections::BTreeSet<super::SpaceId>) {
        if let Some(failed) = &mut *self.failed_reads.borrow_mut() {
            failed.extend(read);
        }
    }
}

/// Why an instance cannot use a place of a list.
type Unmet = (super::SpaceId, RelationId, Option<FieldId>, event::Lack);

/// A dependency keeps watching its source until the last demand leaves.
/// A handle also identifies an immutable instance address. The lease grants
/// no right to follow that address or read anything there.
#[derive(Clone, Copy)]
pub(super) struct Lease {
    pub space: super::SpaceId,
    pub address: Option<(Id, (u64, i64))>,
}

impl Lease {
    /// This writer only adds addresses. A new writer, an unlogged row change
    /// or a commit by another connection calls for a fresh lookup.
    pub fn version(store: &Store) -> Option<(u64, i64)> {
        let (writer, epoch) = store.plan_cache_epoch();
        if !epoch.is_multiple_of(2) {
            return None;
        }
        Some((writer, store.plan_cache_position().ok()?.2))
    }
}

pub(super) struct Worker {
    /// The revision of each lineage whose source was last looked at.
    pub compared: BTreeMap<LineageId, u64>,
    pub(super) space_id: super::SpaceId,
    // The queue takes ownership of this core when its first session joins.
    pub(super) journal: Option<super::restore::Journal>,
    /// When to look for old requests in the restore journal again.
    next_sweep: Option<Instant>,

    pub space: RefCell<Option<ExecSpaceCore>>,
    pub(super) pages: RefCell<Arc<cursor::Pages>>,
    event_rows: RefCell<crate::exec_core::EventRows>,
    pub(super) writer: std::sync::Weak<Peer>,
    #[cfg(test)]
    pub(super) issue_time: Option<u64>,
    /// By how much each reading of `issue_time` moves it on.
    #[cfg(test)]
    pub(super) issue_step: u64,
    /// After this server time the oldest history can be old enough to remove.
    trim_after: i64,
    #[cfg(test)]
    pub(super) trim_time: Option<i64>,
    /// Runs once after a trigger query has read, before the catalog knows it.
    #[cfg(test)]
    pub(super) after_rule_read: Option<Box<dyn FnOnce() + Send>>,
    /// Leaves the rules of a commit to the next opening of the space, as a stop
    /// of the server does.
    #[cfg(test)]
    pub(super) leaves_rules: bool,
    /// Asks for the comparison of `CF_CHECK_LOADS` for one trigger query, and
    /// runs between its two evaluations.
    #[cfg(test)]
    pub(super) between_rule_reads: Option<Box<dyn FnOnce() + Send>>,
    pub(super) issue_deadlines: BTreeMap<u64, u64>,
    /// What the calls of each instance read, or `None` for an instance
    /// without calls that can read another.
    pub(super) call_reads: BTreeMap<[u8; 32], Option<event::CallReads>>,
    /// The instance whose rules the next round starts with, because the last one
    /// ended before it.
    next_instance: Option<commonfabric_core_ir::identity::Id>,
    /// The queued changes of other spaces for which the rules that run as a
    /// person have run. The rest of their events is sent in later rounds.
    served_causes: std::collections::BTreeSet<i64>,
    /// The server's own session for each creator whose rules have run.
    pub(super) creators: BTreeMap<commonfabric_core_store::events::PrincipalId, Creator>,
    /// The plan and the cause that the operator was told of each failed rule.
    pub(super) failed_triggers: BTreeMap<RuleRun, (PlanHash, String)>,
    /// The fields for which the operator was told that an instance on an
    /// earlier plan cannot write a row, or that its value was dropped.
    unmatched: RefCell<std::collections::BTreeSet<(RelationKey, FieldId)>>,
    /// The instances of which the operator was told that something cannot be
    /// read, with their plans.
    unreadable: RefCell<std::collections::BTreeSet<(Id, PlanHash, &'static str)>>,
    /// The rules that have no event left to send, and what can change that.
    pub(super) settled_rules: BTreeMap<RuleKey, event::Settled>,
    /// The spaces that each trigger query reads, as the catalog has them.
    /// `None` until a rule is evaluated.
    pub(super) rule_sources: Option<super::catalog::RuleSources>,
    /// Who caused the changes of a commit that no connected session makes, for
    /// the spaces that read this one.
    pub(super) response_writer: Option<super::routing::RuleWriter>,
    response_turns: crate::connectors::Turns,
    /// The commits of this turn that pages do not show yet.
    pub(super) unpublished: Option<event::Unpublished>,
    pub(super) supplied: Arc<super::system::Supplied>,
    // Only a contiguous row batch can carry a destination check forward.
    pub(super) changed: Option<(u64, std::collections::BTreeSet<[u8; 32]>)>,
    pub(super) plans: SpacePlans,
    mounts: RefCell<bindings::Mounts>,
    pub home: bool,
    pub directory: Reach,
    pub leases: BTreeMap<crate::exec_core::Target, Lease>,
    pub catalog_edges: BTreeMap<super::SpaceId, super::catalog::EdgeKind>,
    pub watching: std::collections::BTreeSet<super::SpaceId>,
    /// The refused writes and the unavailable lists that the log already names.
    pub unmet: RefCell<std::collections::BTreeSet<Unmet>>,
    /// How often `project_with()` ran since the work log last took the number.
    pub projections: std::cell::Cell<u64>,
    pub homes: crate::exec_core::roots::Homes,
    identity: Arc<SpaceIdentity>,
    admission: Option<ReadAdmission>,
    /// The writer epoch and head of the last application commit, resumed
    /// by the next one while the store still holds them (STORE-49).
    sequencing: Sequencing,
    public: u32,
    pub effects: std::sync::Arc<crate::connectors::Registry>,
    pub receipts: Receipts,
    pub pending: bool,
    pub(super) calls: event::calls::Calls,
    pub(super) refresh_demand: std::collections::BTreeSet<(super::SpaceId, u32)>,
    /// Subscriptions with a request over the rate, and when it can be sent.
    held_demand: BTreeMap<(super::SpaceId, u32), u64>,
}

/// What one application commit leaves for the next while no other writer
/// has been in the space.
#[derive(Default)]
struct Sequencing {
    pub(super) state: Option<commonfabric_core_store::sequencer::SequencerState>,
    /// The first free position after the rows that one owner holds in a
    /// relation. Finding it reads a list from end to end, so it is kept between
    /// commits. It is the same as `append_position()` gives, so a run that
    /// loads the list writes the same rows (STORE-32).
    positions: BTreeMap<(RelationKey, [u8; 32]), u64>,
    /// The last batch of the store for which `positions` are right.
    positions_at: (u64, u64),
    /// The plans of recent commits that index rows by functions of them.
    checked: crate::exec_core::Checked,
    /// The plans of the instances that the space could not hold. The log
    /// names each once.
    misfits: std::collections::BTreeSet<PlanHash>,
    /// The scans that the next commit asks for, with their limits.
    scan_limits: Vec<(u64, std::sync::Arc<crate::lifecycle::chain::SessionLimits>)>,
}

/// The instances that a projection has read so far. If it fails, they count for
/// the page that shows it as failed.
struct Dependencies<'a> {
    read: std::collections::BTreeSet<super::SpaceId>,
    notes: &'a ReadNotes,
}

impl std::ops::Deref for Dependencies<'_> {
    type Target = std::collections::BTreeSet<super::SpaceId>;

    fn deref(&self) -> &Self::Target {
        &self.read
    }
}

impl std::ops::DerefMut for Dependencies<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.read
    }
}

impl Drop for Dependencies<'_> {
    fn drop(&mut self) {
        self.notes.failed(std::mem::take(&mut self.read));
    }
}

/// The owner of a row, and its position if it has one.
type Place = ([u8; 32], Option<u64>);

/// Names the relations that a page wants whole for its [`Holds`].
type WantedRelations<'a> = dyn Fn(&BrowserPolicy) -> std::collections::BTreeSet<RelationId> + 'a;

/// What a commit does with the place of a row.
enum RowWrite {
    Placed(Place),
    Removed,
}

/// The rows that a commit writes.
#[derive(Default)]
struct Written {
    rows: BTreeMap<RowKey, RowWrite>,
    /// The former places of the rows that are removed or moved.
    left: BTreeMap<RowKey, Place>,
}

impl Written {
    fn add(&mut self, overlay: &EventOverlay) {
        let rows = overlay.upserts.iter().map(|(key, row)| {
            // A list with expiring rows needs the live rows at read time.
            let at = if row.expiry.is_none() {
                position(row)
            } else {
                None
            };
            let place = (row.owner, at);
            ((*key, row.id), RowWrite::Placed(place))
        });
        self.rows.extend(rows);
        let gone = overlay.deletes.iter();
        self.rows.extend(gone.map(|&row| (row, RowWrite::Removed)));
    }
}

/// The stored position of a row in its owner's list.
fn position(row: &Row) -> Option<u64> {
    let bytes = row.occurrence.as_deref()?.try_into().ok()?;
    Some(u64::from_be_bytes(bytes))
}

impl Sequencing {
    /// How many positions are kept. One takes about 100 bytes.
    const POSITIONS: usize = 4096;

    /// Claims an epoch of the store unless the last claim still holds, and
    /// forgets the positions if somebody else has written since.
    fn claim(
        &mut self,
        store: &mut Store,
        limits: commonfabric_core_store::sequencer::BatchLimits,
    ) -> commonfabric_core_store::binding::Result<
        &mut commonfabric_core_store::sequencer::SequencerState,
    > {
        use commonfabric_core_store::sequencer::SequencerState;
        let state = match self.state.take() {
            Some(state) if state.holds(store)? => state,
            _ => SequencerState::open(store, limits)?,
        };
        if state.last_batch() != self.positions_at {
            self.positions.clear();
        }
        Ok(self.state.insert(state))
    }

    /// A retry can commit a shorter prefix of the prepared writes. Only the
    /// original batch has the places collected from the overlays.
    fn finish_positions(
        &mut self,
        report: &commonfabric_core_store::binding::Result<
            commonfabric_core_store::sequencer::BatchReport,
        >,
        written: &Written,
        appended: &[((RelationKey, [u8; 32]), u64)],
    ) {
        match report {
            Ok(batch) if !batch.wal_retried => {
                self.keep_positions(&batch.changed, written, appended)
            }
            _ => self.positions.clear(),
        }
    }

    /// Keeps the positions that `append_position()` would still give after a
    /// commit. `changed` are the rows that it changed, and `appended` the
    /// positions after the rows that it appended.
    fn keep_positions(
        &mut self,
        changed: &[RowKey],
        written: &Written,
        appended: &[((RelationKey, [u8; 32]), u64)],
    ) {
        if let Some(state) = &self.state {
            self.positions_at = state.last_batch();
        }
        let mut unknown = std::collections::BTreeSet::new();
        let mut unpositioned = std::collections::BTreeSet::new();
        for row in changed {
            match written.rows.get(row) {
                Some(&RowWrite::Placed((owner, position))) => {
                    let list = (row.0, owner);
                    let Some(next) = position.and_then(|at| at.checked_add(1)) else {
                        // An append in this batch cannot establish the end of a
                        // list that also received a row without a lasting position.
                        self.positions.remove(&list);
                        if !appended.is_empty() {
                            unpositioned.insert(list);
                        }
                        continue;
                    };
                    if let Some(kept) = self.positions.get_mut(&list) {
                        *kept = next.max(*kept);
                    }
                }
                Some(RowWrite::Removed) if written.left.contains_key(row) => {}
                // The commit changed a row that the event did not write, or
                // one whose former place is not known.
                _ => {
                    unknown.insert(row.0);
                }
            }
        }
        if !unknown.is_empty() {
            self.positions
                .retain(|(list, _), _| !unknown.contains(list));
        }
        if !written.left.is_empty() {
            let changed: std::collections::BTreeSet<_> = changed.iter().collect();
            for (row, &(owner, position)) in &written.left {
                let list = (row.0, owner);
                let kept = self.positions.get(&list).copied();
                // The last row left. Only the list tells which is the last now.
                let after = position.and_then(|position| position.checked_add(1));
                if after.is_some() && kept == after && changed.contains(row) {
                    self.positions.remove(&list);
                }
            }
        }
        for &(list, next) in appended {
            if !unknown.contains(&list.0)
                && !unpositioned.contains(&list)
                && changed.iter().any(|row| row.0 == list.0)
            {
                if self.positions.len() >= Self::POSITIONS && !self.positions.contains_key(&list) {
                    self.positions.clear();
                }
                self.positions.insert(list, next);
            }
        }
    }

    /// The position that an earlier commit left, if nobody has written since.
    fn position(&self, store: &Store, relation: RelationKey, owner: [u8; 32]) -> Option<u64> {
        let position = *self.positions.get(&(relation, owner))?;
        let last = commonfabric_core_store::sequencer::last_batch(store).ok()?;
        (last == self.positions_at).then_some(position)
    }

    /// The time of an event that is admitted now. It counts whole seconds, and
    /// is never earlier than that of the last commit (SERVER-16).
    fn event_time(&self, store: &Store) -> commonfabric_core_store::binding::Result<i64> {
        Self::time_at(store, self.state.as_ref())
    }

    fn time_at(
        store: &Store,
        state: Option<&commonfabric_core_store::sequencer::SequencerState>,
    ) -> commonfabric_core_store::binding::Result<i64> {
        let last = match state {
            Some(state) if state.holds(store)? => state.coarse_time_ms(),
            _ => store.read(commonfabric_core_store::log::last_time)?,
        };
        Ok(last.max((now() / 1000 * 1000) as i64))
    }
}

impl Worker {
    /// The time that a test has set for the events of rules.
    #[cfg(test)]
    fn test_time(&mut self) -> Option<u64> {
        let time = self.issue_time?;
        self.issue_time = Some(time + self.issue_step);
        Some(time)
    }

    /// How long a round sends events for which nobody waits, if a test decides
    /// it. Where the test sets the time, the events can take as long as they do.
    fn round_limit(&self) -> Option<Duration> {
        #[cfg(test)]
        {
            let directory = self.directory.upgrade();
            let rounds = directory.and_then(|d| d.rounds.lock().unwrap().clone());
            let limit = rounds.map(|rounds| rounds.limit);
            limit.or(self.issue_time.and(Some(Duration::MAX)))
        }
        #[cfg(not(test))]
        None
    }

    pub(super) fn clear_page(&mut self) {
        self.plans.forget_roots();
        self.event_rows.take();
        self.pages.get_mut().page.lock().expect("index page").take();
        self.changed = None;
    }

    /// Keeps what `message` left in its tab, for a page that asks again.
    fn keep_answer(
        &self,
        peer: &super::Peer,
        message: &crate::protocol::EventMessage,
        kept: &crate::exec_core::answers::Kept,
    ) {
        use crate::exec_core::answers::Asked;
        if let Some(directory) = self.directory.upgrade()
            && let Some(asked) = Asked::by(&peer.verified, peer.session.principal, message)
        {
            directory.answers.keep(asked, kept.clone());
        }
    }

    /// Notes the presses that began the change at `at`, for the rules of other
    /// spaces that read this one. If the server stops before it has queued the
    /// change for them, their runs get the text as background.
    fn pressed(&self, at: &SpacePositions, presses: &[String]) {
        if !presses.is_empty()
            && let Some(directory) = self.directory.upgrade()
        {
            let mut pressed = directory.pressed.lock().expect("presses");
            let known = pressed.entry(self.space_id).or_default();
            let at = (at.generation, at.space_position);
            known.extend(presses.iter().map(|press| (at, press.clone())));
        }
    }

    pub(super) fn directory_mount(
        &self,
        peer: &super::Peer,
        instance: [u8; 32],
        hash: PlanHash,
    ) -> bool {
        self.mounts.borrow().get(peer, 0, instance, hash).is_some()
    }

    pub(super) fn delivery_kind(
        &self,
        store: &Store,
        installed: &InstancePlan,
        request: &crate::protocol::SubscribeMessage,
    ) -> crate::exec_core::window::DeliveryKind {
        // A page whose parts cannot be read gets the route that serves both kinds.
        let mounts_instances = self
            .assets(store, installed.hash)
            .ok()
            .and_then(|assets| assets.mounts_instances(installed.hash))
            .unwrap_or(true);
        crate::exec_core::window::DeliveryKind::select(
            &installed.plan,
            request,
            installed.plan.windows(),
            mounts_instances,
            installed.plan.parts.composed(),
        )
    }

    pub(super) fn assets(
        &self,
        store: &Store,
        hash: PlanHash,
    ) -> HostResult<Arc<crate::http::PlanAssets>> {
        self.plans.imports(store, hash)
    }

    pub(super) fn writer_turn(
        &mut self,
        store: &Store,
        queue: Option<&mut super::engine::Engine>,
    ) -> commonfabric_core_store::binding::Result<
        Option<(
            &mut ReadAdmission,
            &mut commonfabric_core_store::sequencer::SequencerState,
        )>,
    > {
        if let (Some(a), Some(state)) = (&mut self.admission, &mut self.sequencing.state)
            && !a.needs_ingress()
            && a.ingress_bound() == commonfabric_core_store::events::reserved_bound(store)?
        {
            // A browser publication hands the current writer claim to the
            // queue. Borrow it back for Leave only while the application
            // still owns the latest ingress block.
            if let Some(queue) = queue
                && queue.paused().sequencing().holds(store)?
            {
                state.take_newer_epoch(queue.paused().sequencing());
            }
            if !state.holds(store)? {
                return Ok(None);
            }
            a.forget_retries();
            return Ok(Some((a, state)));
        }
        Ok(None)
    }

    /// Return the unused suffix to the drained browser queue. The directory
    /// needs a new admission before it can assign another ingress ID.
    pub(super) fn return_ingress(
        &mut self,
        bound: u64,
    ) -> Option<commonfabric_core_store::events::IngressBlock> {
        let held = self.admission.as_ref()?;
        if held.ingress_bound() != bound || held.needs_ingress() {
            return None;
        }
        Some(self.admission.take()?.take_ingress())
    }

    fn reserved(&mut self) -> HostResult<&mut ReadAdmission> {
        self.admission
            .as_mut()
            .ok_or_else(|| "Missing ingress reservation".into())
    }

    /// Reports whether the next admission has to reserve first: the held
    /// block is spent, or another admission of the space reserved after it,
    /// so the identifiers left in it would not be the highest handed out
    /// (STORE-13).
    fn needs_ingress(&self, store: &Store) -> HostResult<bool> {
        Ok(match &self.admission {
            Some(held) => {
                held.needs_ingress()
                    || held.ingress_bound()
                        != commonfabric_core_store::events::reserved_bound(store)?
            }
            None => true,
        })
    }

    /// Leaves an identifier for the next admission after an event settled.
    /// The block is kept from one event to the next, so an event reserves
    /// only when [`Self::needs_ingress`] says it must.
    fn replenish(&mut self, store: &mut Store) -> HostResult<()> {
        if let Some(held) = &mut self.admission {
            held.forget_retries();
        }
        if self.needs_ingress(store)? {
            self.admission = Some(admission(store)?);
        }
        Ok(())
    }

    /// Removes old requests from the restore journal (SERVER-48): when the space
    /// opens with a connector, and once a day while it sends requests. While more
    /// are left, each turn that sends requests removes some.
    pub(super) fn sweep_journal(&mut self, dispatcher: &OutboxDispatcher, policy: &CreationPolicy) {
        const DAY: Duration = Duration::from_secs(24 * 60 * 60);
        if self.next_sweep.is_some_and(|at| Instant::now() < at) {
            return;
        }
        let retention = policy
            .journal_retention_ms
            .unwrap_or(30 * DAY.as_millis() as u64);
        let before = (now() as i64).saturating_sub_unsigned(retention);
        let more = dispatcher.sweep_journal(before).unwrap_or_else(|error| {
            crate::auth::log_error("Cannot remove old entries of the restore journal", error);
            false
        });
        self.next_sweep = (!more).then(|| Instant::now() + DAY);
    }

    fn trim_time(&self) -> i64 {
        #[cfg(test)]
        if let Some(time) = self.trim_time {
            return time;
        }
        now() as i64
    }

    /// Whether the space can hold history that no retry needs any more. The end of
    /// each turn asks, so this does not read the store, which can be busy.
    pub(super) fn has_old_history(&self) -> bool {
        self.trim_time() > self.trim_after
    }

    /// Finds out when the next history is old enough. A space that keeps only its
    /// newest batch has none before a later one is as old as that.
    pub(super) fn schedule_trim(&mut self, core: &SpaceInstance) -> HostResult<()> {
        let window = AdmissionConfig::default()
            .retry_window_ms
            .saturating_add(self.receipts.clock_lead_ms);
        let oldest = core.oldest_history_ms()?;
        self.trim_after = oldest
            .unwrap_or_else(|| self.trim_time())
            .saturating_add_unsigned(window);
        Ok(())
    }

    /// Removes old history (STORE-64), for a short time because the turn makes
    /// writers wait. If old history is left, this returns how long the next trim
    /// waits: not at all if the time was up, and longer if something still needs
    /// the oldest batch.
    pub(super) fn trim_history(
        &mut self,
        core: &mut SpaceInstance,
    ) -> HostResult<Option<Duration>> {
        const PASS: Duration = Duration::from_millis(25);
        let started = Instant::now();
        let time = self.trim_time();
        let wait = loop {
            if !core.retain_outcomes(time, self.receipts.clock_lead_ms)? {
                break super::create::TRIM_RETRY;
            }
            if started.elapsed() >= PASS {
                break Duration::ZERO;
            }
        };
        self.schedule_trim(core)?;
        Ok(self.has_old_history().then_some(wait))
    }

    pub(super) fn needs_maintenance(&self) -> bool {
        self.journal.as_ref().is_some_and(|j| j.needs_maintenance())
            || self.low_ingress()
            || self.plans.has_unreplaced()
    }

    fn low_ingress(&self) -> bool {
        let threshold = (admission_config().block_size.get() / 2).min(8);
        self.admission
            .as_ref()
            .is_some_and(|a| a.remaining_ingress() <= threshold)
    }

    pub(super) fn maintain(
        &mut self,
        core: &mut commonfabric_core_exec::space_instance::SpaceInstance,
    ) -> HostResult<Option<super::restore::Passive>> {
        // While the log is copied, merges would fill the room in it that small
        // commits have, and a reservation would wait for the copy in this turn.
        let store = core.store();
        if store.is_copying_log() && (self.low_ingress() || store.log_is_full()?) {
            return Err(commonfabric_core_store::binding::Error::CheckpointBusy.into());
        }
        // A merge can start a copy, so the reservation goes first.
        if self.low_ingress() {
            self.admission = Some(core.reserve_application(admission_config())?);
            #[cfg(feature = "measure")]
            super::measurement::record(super::measurement::Observation::IngressReplenished);
        }
        // A read can keep the log full for long, and small commits then need the
        // room that a merge would take.
        let store = core.store();
        if store.is_read() && store.log_is_full()? {
            return Err(commonfabric_core_store::binding::Error::CheckpointBusy.into());
        }
        core.maintain_text_indexes()?;
        if let Some(journal) = &mut self.journal
            && journal.needs_maintenance()
        {
            return journal.maintain(4096);
        }
        Ok(None)
    }

    pub(super) fn engine() -> ExecSpaceCore {
        ExecSpaceCore::new(Default::default(), vec![], Default::default())
    }

    pub fn new(store: &mut Store, policy: &CreationPolicy) -> HostResult<Self> {
        let core = Self::engine();
        store.schedule_text_maintenance();
        let mut receipts = Receipts::detached(store, &core)?;
        receipts.clock_lead_ms = policy.clock_lead_ms.unwrap_or(60_000);
        let mut labels = LabelStore::open(store)?;
        let public = match labels.class_shape(0) {
            Some(_) => 0,
            None => labels.write(store, |tx| tx.intern_class(Default::default()))?,
        };
        // Reconcile both durable bounds before exposing the space. A read
        // needs no new ingress, and other writers may advance the bound.
        reservations(store)?;
        Ok(Self {
            journal: None,
            next_sweep: None,
            compared: Default::default(),
            space_id: Default::default(),
            event_rows: Default::default(),
            pages: RefCell::new(core.pages()),
            space: RefCell::new(Some(core)),
            response_writer: None,
            unpublished: None,
            response_turns: Default::default(),
            supplied: policy.supplied.clone(),
            writer: Default::default(),
            issue_deadlines: Default::default(),
            call_reads: Default::default(),
            creators: Default::default(),
            failed_triggers: Default::default(),
            unmatched: Default::default(),
            unreadable: Default::default(),
            settled_rules: Default::default(),
            rule_sources: None,
            #[cfg(test)]
            issue_time: None,
            #[cfg(test)]
            issue_step: 0,
            next_instance: None,
            served_causes: Default::default(),
            trim_after: i64::MAX,
            #[cfg(test)]
            trim_time: None,
            #[cfg(test)]
            after_rule_read: None,
            #[cfg(test)]
            leaves_rules: false,
            #[cfg(test)]
            between_rule_reads: None,
            changed: None,

            plans: Default::default(),
            mounts: Default::default(),
            home: false,
            directory: Default::default(),
            leases: Default::default(),
            catalog_edges: Default::default(),
            watching: Default::default(),
            unmet: Default::default(),
            projections: Default::default(),
            homes: Default::default(),
            identity: Arc::new(store.space_identity()?),
            receipts,
            pending: false,
            calls: Default::default(),
            refresh_demand: Default::default(),
            held_demand: Default::default(),
            effects: Default::default(),
            // Do not hold a retry reader for an empty ingress block.
            admission: None,
            sequencing: Sequencing::default(),
            public,
        })
    }

    /// What a read on a copy of the space needs of this worker. `store` is the
    /// copy, and `core` its engine. All that a read finds or loads stays in the
    /// result. It shares the verified plans, which no position changes, and the
    /// values of the session's open pages.
    pub(super) fn reading_copy(
        &self,
        core: ExecSpaceCore,
        store: &Store,
        copied: &Copied,
    ) -> HostResult<Self> {
        Ok(Self {
            journal: None,
            next_sweep: None,
            compared: Default::default(),
            space_id: self.space_id,
            event_rows: Default::default(),
            pages: RefCell::new(core.pages()),
            receipts: Receipts::detached(store, &core)?,
            space: RefCell::new(Some(core)),
            response_writer: None,
            unpublished: None,
            response_turns: Default::default(),
            supplied: self.supplied.clone(),
            writer: Default::default(),
            call_reads: Default::default(),
            issue_deadlines: Default::default(),
            creators: Default::default(),
            failed_triggers: Default::default(),
            unmatched: Default::default(),
            unreadable: self.unreadable.clone(),
            settled_rules: Default::default(),
            rule_sources: None,
            #[cfg(test)]
            issue_time: self.issue_time,
            #[cfg(test)]
            issue_step: self.issue_step,
            next_instance: None,
            served_causes: Default::default(),
            trim_after: i64::MAX,
            #[cfg(test)]
            trim_time: None,
            #[cfg(test)]
            after_rule_read: None,
            #[cfg(test)]
            leaves_rules: self.leaves_rules,
            #[cfg(test)]
            between_rule_reads: None,
            changed: None,
            plans: self.plans.reading_copy(),
            mounts: RefCell::new(self.mounts.borrow().clone()),
            home: self.home,
            directory: Reach {
                shared: self.directory.downgrade(),
                copied: Some(copied.clone()),
            },
            leases: Default::default(),
            catalog_edges: Default::default(),
            watching: Default::default(),
            unmet: Default::default(),
            projections: Default::default(),
            homes: self.homes.reading_copy(copied.clone()),
            identity: self.identity.clone(),
            admission: None,
            sequencing: Sequencing::default(),
            public: self.public,
            effects: self.effects.clone(),
            pending: false,
            calls: Default::default(),
            refresh_demand: Default::default(),
            held_demand: Default::default(),
        })
    }
}

struct TextRead {
    query: QueryId,
    site: commonfabric_core_exec::eval::postings::Site,
}

#[derive(Default)]
struct MountedSearch {
    sites: BTreeMap<QueryId, commonfabric_core_exec::eval::postings::Site>,
    classes: BTreeMap<u32, commonfabric_core_kernel::TimedLabel>,
}

/// Last whole second for which every input of a projection is current.
#[derive(Clone, Copy, Default)]
pub(crate) struct ProviderExpiry(pub(crate) Option<i64>);

impl ProviderExpiry {
    pub(crate) fn include(&mut self, other: Self) {
        self.0 = self.0.into_iter().chain(other.0).min();
    }

    /// Whether an input changed before `time`.
    pub(crate) fn passed(self, time: i64) -> bool {
        self.0.is_some_and(|end| end < time)
    }

    /// The expiry of a row that an evaluation at `time` reads. A row that
    /// expired earlier is not part of it and sets no end.
    pub(crate) fn row(end: Option<i64>, time: u64) -> Self {
        Self(end.filter(|&end| u64::try_from(end).is_ok_and(|end| end >= time)))
    }

    /// The end of the current date or time bucket that `views` read. A view
    /// declares the inputs of its queries.
    pub(crate) fn views<'a>(
        plan: &ExecutablePlan,
        views: impl IntoIterator<Item = &'a ViewId>,
        time: u64,
    ) -> Self {
        let mut expiry = Self::default();
        for view in views.into_iter().filter_map(|id| plan.views.get(id)) {
            expiry.include(Self::clock(&view.inputs, time));
        }
        expiry
    }

    /// As `views`, for `view` and every view that its template can show.
    pub(crate) fn shown(plan: &ExecutablePlan, view: ViewId, time: u64) -> Self {
        match cursor::mounted(plan, view, false) {
            Some((mut views, _)) => {
                views.insert(view);
                Self::views(plan, &views, time)
            }
            None => Self::plan(plan, time),
        }
    }

    /// The end of the current date or time bucket that any view or query of
    /// `plan` reads. A provider does not know which of its exports are used.
    pub(crate) fn plan(plan: &ExecutablePlan, time: u64) -> Self {
        let mut expiry = Self::views(plan, plan.views.keys(), time);
        for query in plan.queries.values() {
            expiry.include(Self::clock(&query.inputs, time));
        }
        expiry
    }

    /// The end of the current date or time bucket in `inputs`, whichever comes
    /// first (LANG-47).
    pub(crate) fn clock<'a>(inputs: impl IntoIterator<Item = &'a ViewInput>, time: u64) -> Self {
        Self(
            inputs
                .into_iter()
                .filter_map(ViewInput::period)
                .filter_map(|period| {
                    i64::try_from((time - time % period).saturating_add(period - 1)).ok()
                })
                .min(),
        )
    }
}

#[derive(Clone)]
enum Capture {
    Window(Option<subscription::Publication>),
    Provider,
    /// Another instance of the space, from which a page or an event only reads.
    Member,
    Preview,
    /// The root of the space, for the wishes of a read or a handler.
    Root,
}

struct HistoricalRender {
    positions: Positions,
    state: commonfabric_core_store::log::RenderState,
}

struct Projection {
    head: commonfabric_core_store::image::Positions,
    /// Collects the requests that views of this projection compute.
    requests: Option<std::rc::Rc<Requests>>,
    page: Option<crate::exec_core::window::Inputs>,
    mount_members: Option<commonfabric_core_store::members::Members>,
    preview_rows: Option<subscription::PreviewRows>,
    /// The relations of which every row that this reader can have was loaded.
    complete: std::collections::BTreeSet<RelationId>,
    historical: Option<Box<HistoricalRender>>,
    provider_rows: Option<Vec<ConfirmedRow>>,
    provider_expiry: ProviderExpiry,
    narrowed: bool,
    pins: crate::exec_core::WindowTargets,
    handles: Vec<commonfabric_core_exec::RowKey>,
    mounted: MountedSearch,
    search: Option<TextRead>,
    seeks: BTreeMap<(RelationId, SearchIndexId), Vec<u32>>,
    configured: bool,
    origins: pattern::Origins,
    borrowed: event::Borrowed,
    external_fields: std::collections::BTreeSet<FieldUse>,
    member_branch: Option<commonfabric_core_store::history::Branch>,
    contextual: context::Rows,
    local: Vec<ConfirmedRow>,
    whole: WholeRows,
    policy: BrowserPolicy,
    session: BrowserSession,
    world: World,
    home_inputs: BTreeMap<InputId, commonfabric_core_exec::Datum>,
    labels: LabelDictionary,
    classes: LabelStore,
    publication: Option<subscription::PublicationRead>,
    positions: Positions,
    dependencies: std::collections::BTreeSet<[u8; 32]>,
    omissions: BTreeMap<(QueryId, commonfabric_core_exec::RowKey), (PlanHash, ViewId)>,
}

/// A label that no clearance allows, whichever persons the reader stands for.
pub(crate) fn nobody() -> Label {
    Label {
        confidentiality: vec![vec![]],
        integrity: vec![],
    }
}

// The short partition selects a user clock. Check the full principal and
// instance together for row ownership, including on partition collisions.
pub(crate) fn owner(instance: [u8; 32], principal: [u8; 32], scope: Scope) -> [u8; 32] {
    if scope == Scope::PerUser {
        commonfabric_core_ir::bundle::content_hash(&[instance, principal].concat())
    } else {
        instance
    }
}

pub(crate) fn row_scope(
    instance: [u8; 32],
    actor: commonfabric_core_store::events::PrincipalId,
    scope: Scope,
) -> commonfabric_core_store::binding::RowScope {
    commonfabric_core_store::binding::RowScope {
        owner: owner(instance, actor.0, scope),
        partition: if scope == Scope::PerSpace {
            0
        } else {
            crate::exec_core::partition(actor)
        },
    }
}

#[cfg(test)]
thread_local! {
    /// The rows that this thread decoded from the image of a space.
    pub(crate) static DECODED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

type EventLabels = std::cell::Cell<Option<Box<LabelStore>>>;

/// Reads the space for one evaluation, including the instances it calls.
struct Execution<'a> {
    fresh: event::calls::NewSpaces,
    /// A merge has the live space but no tab of the original writer.
    replaying: bool,
    /// The main writer lends its dictionary to the event's first projection.
    event_labels: Option<&'a EventLabels>,
    // The projection of the pressed application, for this invocation only.
    applied: Option<Box<std::cell::Cell<Option<windows::Application>>>>,
    // Gesture evidence belongs to the admission even when the handler refuses.
    render_slice: std::cell::Cell<Option<Vec<u8>>>,
    /// What the handler of a rule's event used, for the label of its refusal.
    used: commonfabric_core_exec::firing::Used,

    /// The person whose event began the chain in which a rule sends this one.
    /// The requests of the event count for this person.
    began: Option<commonfabric_core_store::events::PrincipalId>,

    /// Whether nobody started the chain, or too many answers in a row lie between
    /// the person and this event (EFFECT-87).
    unattended: bool,

    /// When a rule's event can be tried again, if it asks for more requests than
    /// its person has left in this interval.
    over_rate: std::cell::Cell<Option<u64>>,

    /// The daily number of the space, if the event would exceed it.
    over_day: std::cell::Cell<Option<u32>>,
    render_positions: Option<Positions>,
    creation: Option<(&'a compose::Child, &'a [FactoredLabel])>,
    member_asset: Option<&'a Arc<PlanAsset>>,
    windows: Option<&'a std::collections::BTreeSet<RelationId>>,
    wanted: Option<&'a WantedRelations<'a>>,
    capture: Option<Capture>,
    live: Option<&'a Live>,
    core: Option<&'a commonfabric_core_exec::space_instance::SpaceInstance>,
    store: &'a Store,
    reader: &'a std::cell::RefCell<commonfabric_core_store::binding::Reader>,
    application: &'a Worker,
    /// What this evaluation reads outside its space.
    notes: &'a ReadNotes,
    generation: u64,
}

/// Reads role inputs in the same snapshot for a live event and a branch replay.
pub(in crate::directory) fn stored_roles(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    plans: &SpacePlans,
    installed: &InstancePlan,
    id: Id,
    labels: &mut LabelStore,
    mut depends: impl FnMut([u8; 32]),
) -> commonfabric_core_store::binding::Result<inputs::Roles> {
    use commonfabric_core_exec::space_instance::following::{executable_bytes, plan_lock_in};

    let plan = &installed.plan;
    let bindings = snapshot.bindings(id)?;
    let lenders = inputs::lenders(plan, &bindings);
    for lender in &lenders {
        depends(*lender.as_bytes());
    }
    let lock = inputs::role_lock(plan, installed.lock.as_deref());
    let lock = lock.as_ref();
    let present = inputs::Present::stored(snapshot, plan, lock, id, &bindings, &lenders)?;
    let policies: Vec<_> = plan.policies.values().collect();
    let declared = |hash| {
        let bytes = executable_bytes(snapshot, hash)?;
        Ok(bytes.and_then(|bytes| plans.declared_in_snapshot(hash, &bytes)))
    };
    let mut roles = inputs::policy_roles(
        snapshot, labels, &policies, &bindings, &present, declared, depends,
    )?;
    if !roles.is_empty()
        && let Some(owner) = snapshot.instance(id)?
        && owner.plan != installed.hash
    {
        let lock = plan_lock_in(snapshot, owner.plan)?;
        let lock = inputs::stored_lock(lock.as_deref());
        if let Some(current) = declared(owner.plan)? {
            inputs::keep_visible_roles(&current, lock.as_ref(), &bindings, &mut roles);
        } else {
            roles.values_mut().for_each(|people| *people = None);
        }
    }
    Ok(roles)
}

/// The classes missing for this person's policy audiences and for the labels
/// of shared places and their indexes when this person writes (LABEL-130).
fn unregistered_audiences(
    space: [u8; 32],
    plan: &ExecutablePlan,
    roles: &BTreeMap<InputId, Vec<String>>,
    actor: commonfabric_core_store::events::PrincipalId,
    labels: &LabelStore,
) -> HostResult<Vec<commonfabric_core_kernel::Label>> {
    let mut missing = Vec::new();
    let name = did(&actor.0);
    let readers =
        |def: &PolicyDef| crate::exec_core::space_audience(plan, space, def, &name, roles);
    let declared = plan.policies.values().flat_map(readers);
    let stored = crate::exec_core::stored_labels(plan, actor, readers);
    for label in declared.chain(stored) {
        if labels.find_class(&label.clone().try_into()?).is_none() {
            missing.push(label);
        }
    }
    Ok(missing)
}

impl Live {
    /// Registers the viewer-dependent policy classes for a directory mount.
    pub(in crate::directory) fn prepare_view(
        mut self,
        peer: &Peer,
        instance: [u8; 32],
        plan: &InstancePlan,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let actor = peer.session.principal;
        let mut sites = plan
            .plan
            .queries
            .iter()
            .filter_map(|(&id, query)| {
                commonfabric_core_exec::eval::postings::Site::new(&plan.plan, query, 0)
                    .map(|site| (id, site.relation))
            })
            .peekable();
        let missing_site = sites.peek().is_some()
            && self.reader.borrow_mut().read(|s| {
                let relations = s.relations();
                for (id, relation) in sites {
                    if relations.contains(&RelationKey {
                        lineage: plan.plan.header.lineage,
                        relation,
                    }) && ExecSpaceCore::directory_site(s, &plan.plan, plan.hash, id)?.is_none()
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            })?;
        if missing_site {
            let mut store = self.core.into_store()?;
            ExecSpaceCore::ensure_directory_text(
                &mut store,
                &plan.plan,
                plan.hash,
                &mut self.application.sequencing.checked,
            )?;
            self.core = commonfabric_core_exec::space_instance::SpaceInstance::open(
                store,
                settings.sender_role,
            )?;
            settings.configure(&mut self.core);
        }
        self.prepare_actor(actor, instance, plan, settings)
    }

    /// Resolves the instance's roles to find which policy audiences and labels
    /// for stored values and indexes the space still needs for `actor`.
    fn missing_audiences(
        &self,
        actor: commonfabric_core_store::events::PrincipalId,
        instance: [u8; 32],
        installed: &InstancePlan,
        labels: &mut LabelStore,
    ) -> HostResult<Vec<commonfabric_core_kernel::Label>> {
        let plan: &ExecutablePlan = &installed.plan;
        if plan.policies.is_empty() {
            return Ok(vec![]);
        }
        // Only a policy that names an input needs the stored bindings.
        // Principal and space audiences still need their classes registered.
        let roles = if inputs::uses_roles(plan) {
            let id = Id::from_bytes(instance);
            let roles = self.reader.borrow_mut().read(|s| {
                stored_roles(s, &self.application.plans, installed, id, labels, |_| {})
            })?;
            inputs::people(roles)
        } else {
            BTreeMap::new()
        };
        unregistered_audiences(self.core.space_id(), plan, &roles, actor, labels)
    }

    /// Adds the labels of an instance's policies for `actor` to the space.
    fn prepare_actor(
        mut self,
        actor: commonfabric_core_store::events::PrincipalId,
        instance: [u8; 32],
        plan: &InstancePlan,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        // A person's first press can be on a branch. Its log needs the class
        // of the tab's arguments even if the person has never written on the main line.
        let from_page = plan.branch.is_some() && plan.ui.is_some();
        if plan.plan.policies.is_empty() && !from_page {
            return Ok(self);
        }
        let mut labels = LabelStore::open(self.core.store())?;
        let mut missing = self.missing_audiences(actor, instance, plan, &mut labels)?;
        if from_page {
            let supplied = event::authored(actor);
            if labels.find_class(&supplied.clone().try_into()?).is_none() {
                missing.push(supplied);
            }
        }
        if !missing.is_empty() {
            let mut store = self.core.into_store()?;
            labels.write(&mut store, |tx| {
                for label in missing {
                    tx.intern_class(label)?;
                }
                Ok(())
            })?;
            if let Some(engine) = &mut self.engine {
                engine.paused().replace_labels(labels);
            }
            self.core = commonfabric_core_exec::space_instance::SpaceInstance::open(
                store,
                settings.sender_role,
            )?;
            settings.configure(&mut self.core);
        }
        Ok(self)
    }

    /// Adds the labels that the policies of an instance have for the readers of the
    /// open subscriptions on `branch`. The people of a role can have changed in one
    /// of `instances`, or in any if there are none.
    pub(in crate::directory) fn prepare_subscribers(
        &mut self,
        instances: Option<&[[u8; 32]]>,
        branch: Option<u64>,
    ) -> HostResult<()> {
        let mut readers = BTreeMap::new();
        for subscriber in self.subscribers.values() {
            let Some(peer) = subscriber.peer.upgrade() else {
                continue;
            };
            for demand in subscriber.demands.values() {
                let Some(read) = &demand.application else {
                    continue;
                };
                let affected =
                    |id: &[u8; 32]| read.instance() == *id || read.dependencies.contains(id);
                let key = (peer.session.principal, read.instance(), demand.branch);
                if (branch.is_none() || demand.branch == branch)
                    && instances.is_none_or(|changed| changed.iter().any(affected))
                    && inputs::uses_roles(&read.window.plan)
                    && let std::collections::btree_map::Entry::Vacant(entry) = readers.entry(key)
                    && let Some(plan) = read.current(self, &peer, demand.branch)
                {
                    entry.insert(plan);
                }
            }
        }
        if readers.is_empty() {
            return Ok(());
        }
        let mut labels = LabelStore::open(self.core.store())?;
        let mut missing = vec![];
        for ((actor, instance, _), plan) in readers {
            missing.extend(self.missing_audiences(actor, instance, &plan, &mut labels)?);
        }
        if !missing.is_empty() {
            self.core.reserve_classes(&missing)?;
            if let Some(engine) = &mut self.engine {
                let labels = LabelStore::open(self.core.store())?;
                engine.paused().replace_labels(labels);
            }
        }
        Ok(())
    }

    /// Reserves application ingress under the exclusive space turn when the
    /// next admission needs it.
    fn with_ingress(self) -> HostResult<Self> {
        if self.application.needs_ingress(self.core.store())? {
            return self.reserve_ingress();
        }
        Ok(self)
    }

    fn reserve_ingress(mut self) -> HostResult<Self> {
        let (mut store, resume) = self.core.pause_rows()?;
        self.application.admission = Some(admission(&mut store)?);
        self.core = resume(store)?;
        Ok(self)
    }

    fn execution(&self) -> Execution<'_> {
        Execution {
            fresh: Default::default(),
            replaying: false,
            event_labels: None,
            applied: None,
            render_slice: Default::default(),
            used: Default::default(),
            began: None,
            unattended: false,
            over_rate: Default::default(),
            over_day: Default::default(),
            render_positions: None,
            creation: None,
            member_asset: None,
            windows: None,
            wanted: None,
            capture: None,
            live: Some(self),
            core: Some(&self.core),
            store: self.core.store(),
            reader: &self.reader,
            application: &self.application,
            notes: &self.notes,
            generation: self.generation,
        }
    }

    /// Limits the consumer before resolving the handles selected by its view.
    /// `wishes` also reads what the plan wishes for from the root. An event does
    /// that itself, for its handler alone.
    #[allow(clippy::too_many_arguments)]
    fn projection_of(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        installed: &InstancePlan,
        skip: bool,
        named: Option<cursor::Named>,
        windows: &std::collections::BTreeSet<RelationId>,
        wanted: Option<&WantedRelations<'_>>,
        capture: Option<Capture>,
        limit: Option<&ReadLimit>,
        wishes: bool,
        began: Option<commonfabric_core_store::events::PrincipalId>,
        event_labels: Option<&EventLabels>,
    ) -> Option<Projection> {
        let mut execution = self.execution();
        execution.event_labels = event_labels;
        execution.began = began;
        execution.capture = capture;
        execution.windows = Some(windows);
        execution.wanted = wanted;
        let mut current = execution.project_with(
            peer.session.principal,
            Some(peer),
            instance,
            installed,
            skip,
            &mut LabelDictionary::new(),
            named,
            limit,
        )?;
        // The checked template walk resolves each address that reaches the
        // page. It records a dependency when the choice of opening needs
        // the target's audience. Reading every provider here would also
        // subscribe this page to every change of every card.
        if matches!(execution.capture, Some(Capture::Window(_)))
            && peer.verified.parts
            && installed.plan.addresses_only()
        {
            current.handles.clear();
        }
        let trail = Trail::new(instance);
        if wishes {
            return self.compose_projection(peer, installed, skip, current, &trail);
        }
        self.compose_handles(peer, installed, skip, &mut current, &trail)?;
        Some(current)
    }
}

/// What the root of a space declares about one of its exports.
#[derive(Clone, Copy)]
enum Offer {
    /// The space has no root that runs.
    NoRoot,
    /// The root exports nothing by that name.
    Missing(Id),
    /// The declaration does not settle it.
    Other,
}

impl Offer {
    /// A private branch has its own version of the root's pattern. It can still
    /// hold a root that is gone from the main line.
    fn read(
        reader: &mut commonfabric_core_store::binding::Reader,
        live: &Live,
        branch: Option<&(
            commonfabric_core_exec::space_instance::BranchView,
            super::branch::Image,
        )>,
        name: &Text,
    ) -> Option<Self> {
        let core = &live.core;
        let gone = |id| branch.is_some_and(|(view, image)| !image.holds(live, view, id));
        let Some(root) = reader.read(|s| s.root_instance()).ok()? else {
            let absent =
                branch.is_none() || !core.root_made() || core.made_root().is_some_and(gone);
            return Some(if absent { Self::NoRoot } else { Self::Other });
        };
        if gone(root.id) {
            return Some(Self::NoRoot);
        }
        let label = reader.read(|s| s.instance_label(root.id)).ok()?;
        if !core.live_instance(root.id) || label.unwrap_or(0) != 0 {
            return Some(Self::Other);
        }
        let (hash, bytes) = match branch {
            None => (root.plan, reader.read(|s| s.plan_bytes(root.plan)).ok()?),
            Some((_, image)) => {
                let Some(version) = image.version(root.lineage) else {
                    return Some(Self::Other);
                };
                let hash = PlanHash(version.hash);
                let stored = || core.executable_bytes(hash).ok().flatten();
                (hash, version.executable.clone().or_else(stored))
            }
        };
        let plans = &live.application.plans;
        let plan = bytes.and_then(|bytes| plans.declared(core.store(), hash, &bytes));
        if plans.refusal(hash).is_some() {
            // To its readers a root that does not run is as if removed (LIFE-98).
            return Some(Self::NoRoot);
        }
        let missing = plan.is_some_and(|plan| {
            let mut outputs = plan.interface.outputs.values();
            outputs.all(|output| output.name.current != *name)
        });
        Some(if missing {
            Self::Missing(root.id)
        } else {
            Self::Other
        })
    }
}

impl Execution<'_> {
    fn project_for(
        &self,
        actor: commonfabric_core_store::events::PrincipalId,
        peer: Option<&Peer>,
        instance: [u8; 32],
        installed: &InstancePlan,
        skip: bool,
    ) -> Option<Projection> {
        let limit = peer
            .zip(self.live)
            .and_then(|(peer, live)| peer.limit(live));
        self.project_with(
            actor,
            peer,
            instance,
            installed,
            skip,
            &mut LabelDictionary::new(),
            None,
            limit.as_ref(),
        )
    }

    /// The projection takes `labels`. They stay with the caller if it fails.
    ///
    /// `named` is the relations the request reads, or `None` to load every
    /// relation. A branch read loads every relation.
    ///
    /// `limit` is that of the session which is shown the result. An event has none:
    /// its handler reads what the person may read, and the limit applies to what the
    /// session is told.
    #[allow(clippy::too_many_arguments)]
    fn project_with(
        &self,
        actor: commonfabric_core_store::events::PrincipalId,
        peer: Option<&Peer>,
        instance: [u8; 32],
        installed: &InstancePlan,
        skip: bool,
        labels: &mut LabelDictionary,
        named: Option<cursor::Named>,
        limit: Option<&ReadLimit>,
    ) -> Option<Projection> {
        let count = &self.application.projections;
        count.set(count.get() + 1);
        let plan = &installed.plan;
        let root_read = matches!(self.capture, Some(Capture::Root));
        // The session that merges a branch can have a read grant of its
        // own. It cannot lend that grant to the writer of a replayed event.
        let reader_session = peer.filter(|p| {
            !self.replaying
                || p.session.principal == actor
                || p.verified.unrestricted() && !p.verified.has_read_grant()
        });
        let delegated = reader_session
            .filter(|_| installed.branch.is_none())
            .and_then(|p| {
                let core = self.core?;
                let person = p.verified.reader(&core.space_id())?;
                (core.role(person)?.can_read()
                    && p.verified.admits_read_space(
                        &commonfabric_core_exec::roles::SpaceRoles::new(core.store().members()),
                    ))
                .then_some(person)
            });
        let principal = actor.0;
        let partition = crate::exec_core::partition(actor);
        let mut reader = self.reader.borrow_mut();
        let publication = match &self.capture {
            Some(Capture::Window(publication)) => publication.as_ref(),
            _ => None,
        };
        let (mut store, head, mut publication) = reader
            .read(|s| {
                if self.capture.is_none()
                    && self.creation.is_none()
                    && let Some(labels) = self.event_labels.and_then(|slot| slot.take())
                    && let Some(core) = self.core
                    && labels.current_for_event(s, core.store())
                {
                    return Ok(Some((*labels, s.image_positions()?, None)));
                }
                Ok(subscription::PublicationRead::load(
                    s,
                    self.store,
                    publication,
                ))
            })
            .ok()??;
        let mut rows = vec![];
        let creation = self
            .creation
            .filter(|(child, _)| child.id().as_bytes() == &instance);
        let initial = match creation {
            Some((child, staged)) => {
                Some(child.initial(self.live?, actor, &mut store, staged, &mut rows)?)
            }
            None => None,
        };
        // One time decides which rows have expired, at the load and after it.
        let time = reader.snapshot_time().unwrap_or_else(|| now() / 1000);
        // Headless verbs address the same storage as the mounted template.
        // Looking up its bindings here does not give the verb UI evidence.
        let root = if installed.ui.is_none()
            && let Some(core) = self.core
        {
            Some(Ui::load(core.store(), plan, installed.hash, instance)?).filter(Ui::configured)
        } else {
            None
        };
        let mut branch_ui = None;
        let ui = installed.ui.as_ref().or(root.as_ref());
        let configured = ui.is_some_and(Ui::configured);
        let other_owners = if configured {
            reader
                .read(|s| s.other_instance_owners(plan.header.lineage, instance))
                .ok()?
        } else {
            Default::default()
        };
        let personal = std::cell::OnceCell::new();
        let owns = |relation: RelationId, id| {
            let scope = plan.relations[&relation].scope;
            if configured {
                // Configured collections can carry author IDs. A sibling
                // directory instance owns its own rows in the same schema.
                match scope {
                    Scope::PerSpace => !other_owners.contains(&id),
                    Scope::PerUser => id == principal,
                    Scope::PerSession => false,
                }
            } else {
                match scope {
                    Scope::PerSpace => id == instance,
                    Scope::PerUser => {
                        id == *personal.get_or_init(|| owner(instance, principal, scope))
                    }
                    Scope::PerSession => false,
                }
            }
        };
        let stored_relations = |s: &commonfabric_core_store::binding::Snapshot<'_>| {
            s.relations()
                .into_iter()
                .filter(|key| {
                    key.lineage == plan.header.lineage
                        && plan
                            .relations
                            .get(&key.relation)
                            .is_some_and(|d| d.scope != Scope::PerSession)
                })
                .collect::<Vec<_>>()
        };
        let historical = self
            .render_positions
            .filter(|p| {
                p.space != head.space_position
                    || p.user
                        .is_some_and(|u| u != *head.partitions.get(&partition).unwrap_or(&0))
            })
            .map(|positions| {
                reader.read(|s| {
                    let relations = stored_relations(s);
                    let state = commonfabric_core_store::log::rebuild_render(
                        s,
                        head.generation,
                        positions.space,
                        positions.user.map(|u| (partition, u)),
                        &relations,
                    )?;
                    Ok(Box::new(HistoricalRender { positions, state }))
                })
            })
            .transpose()
            .ok()?;
        // Empty while the request can need every relation.
        let scanned = std::cell::OnceCell::<std::collections::BTreeSet<RelationId>>::new();
        let selected = Selected {
            plan,
            answers: crate::exec_core::AnswerReaders {
                instance,
                actor,
                delegated,
            },
            partition,
        };
        let belongs = |key: RelationKey,
                       row: &commonfabric_core_store::image::Row,
                       field: &selected::Field<'_>| {
            selected.has(key.relation, owns, row, field)
        };
        // The rows of a relation that `wanted` selects. The relation also has the
        // rows of every other instance of the pattern in this space, which are
        // not decoded. Only the independent load oracle and historical replay
        // read a full relation from the snapshot. Live reads share the
        // sequenced root.
        let relation_rows = |snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
                             key: RelationKey,
                             wanted: &Wanted<'_>|
         -> commonfabric_core_store::binding::Result<
            Vec<commonfabric_core_store::image::Row>,
        > {
            let whole = |row: &commonfabric_core_store::image::Row| {
                wanted(row, &|id| row.fields.get(&id).cloned())
            };
            if let Some(render) = &historical {
                return Ok(render
                    .state
                    .rows
                    .get(&key)
                    .into_iter()
                    .flat_map(|r| r.values().cloned())
                    .map(Into::into)
                    .filter(whole)
                    .collect());
            }
            let scan = || -> commonfabric_core_store::binding::Result<
                Vec<commonfabric_core_store::image::Row>,
            > {
                Ok(snapshot
                    .scan_relation(key)?
                    .into_iter()
                    .map(Into::into)
                    .collect())
            };
            let Some(live) = self.live else {
                let mut rows = scan()?;
                rows.retain(whole);
                return Ok(rows);
            };
            // All instances share this image, so it has the table's fields.
            let def = &plan.relations[&key.relation];
            let table = layout::installed_plan(&self.application.plans, snapshot, key, def)?;
            let table: &ExecutablePlan = match &table {
                Some((_, installed)) => installed,
                None => plan,
            };
            let (root, work) = live
                .with_space_engine(|engine| {
                    let scans = |r| scanned.get().is_none_or(|s| s.contains(&r));
                    engine.directory_root(live.core.store(), table, key.relation, scans, &head)
                })
                .map_err(|_| {
                    commonfabric_core_store::binding::Error::Format("Cannot load directory image")
                })?;
            // Account cold relation hydration on the request's read work (TGT-5).
            snapshot.add_work(work);
            let source =
                root.relation(key)
                    .ok_or(commonfabric_core_store::binding::Error::Format(
                        "Missing directory relation",
                    ))?;
            if cursor::check_loads() {
                // Live reads also establish the sequenced image for the next
                // commit. Check the portable fields and labels against SQLite
                // without projecting index metadata into the reader's world.
                let whole = scan()?;
                assert_eq!(source.slots().count(), whole.len(), "Directory row count");
                for mut row in whole {
                    let slot = source.slot(&row.id).expect("Missing directory row");
                    row.visibility.clear();
                    assert!(
                        source.unindexed_row(slot).as_ref() == Some(&row),
                        "Directory row disagrees with snapshot"
                    );
                }
            }
            let unreadable =
                || commonfabric_core_store::binding::Error::Format("Unreadable directory row");
            let mut kept = self.event_labels.map(|_| {
                let mut kept = self.application.event_rows.borrow_mut();
                kept.begin(
                    instance,
                    installed.hash,
                    live.core.store().unlogged_row_writes(),
                    &head,
                );
                kept
            });
            let mut rows = Vec::new();
            for slot in source.slots() {
                let header = source.row_header(slot).ok_or_else(unreadable)?;
                if selected::try_wanted(wanted, &header, |id| source.try_field(slot, id))? {
                    let load = || {
                        #[cfg(test)]
                        DECODED.set(DECODED.get() + 1);
                        source.unindexed_row(slot)
                    };
                    let row = match &mut kept {
                        Some(kept) => kept.read(key, &header, load),
                        None => load(),
                    }
                    .ok_or_else(unreadable)?;
                    if cursor::check_loads() {
                        assert_eq!(source.unindexed_row(slot).as_ref(), Some(&row));
                    }
                    rows.push(row);
                }
            }
            Ok(rows)
        };
        let belongs_to_read = |key, row: &commonfabric_core_store::image::Row| {
            belongs(key, row, &|id| row.fields.get(&id).cloned())
        };
        let mut collect = |key: RelationKey, row: commonfabric_core_store::image::Row| {
            if belongs_to_read(key, &row) {
                rows.push(ConfirmedRow {
                    relation: key.relation,
                    row,
                });
            }
        };
        // The plan that another instance runs, for the rules that it declares.
        let declared = |snapshot: &commonfabric_core_store::binding::Snapshot<'_>, hash| {
            let bytes = commonfabric_core_exec::space_instance::following::executable_bytes(
                snapshot, hash,
            )?;
            let plans = &self.application.plans;
            commonfabric_core_store::binding::Result::Ok(
                bytes.and_then(|b| plans.declared_in_snapshot(hash, &b)),
            )
        };
        // The readers that the owner of a relation declares and the plan that this
        // projection evaluates does not.
        let owner_readers = |snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
                             owner: &commonfabric_core_store::instances::Instance,
                             relation,
                             labels: &mut LabelStore,
                             dependencies: &mut Dependencies<'_>| {
            let readers = owner_readers::OwnerReaders::resolve(
                (snapshot, self.core),
                &self.application.plans,
                (owner, relation),
                (installed.hash, plan),
                &did(&actor.0),
                labels,
                |provider| {
                    dependencies.insert(provider);
                },
            )?;
            commonfabric_core_store::binding::Result::Ok(
                Some(readers).filter(|readers| !readers.is_empty()),
            )
        };
        let mut dependencies = Dependencies {
            read: Default::default(),
            notes: self.notes,
        };
        let mut borrowed = event::Borrowed::new();
        let mut restricted = BTreeMap::new();
        let mut member_branch = None;
        let mut branch_keys = None;
        let mut complete = std::collections::BTreeSet::new();
        let mut contextual = context::Rows::default();
        let mut append_positions = BTreeMap::new();
        let mut seeks = BTreeMap::new();
        let mut pending_windows = Vec::new();
        let text_edits = named.as_ref().is_none_or(|n| n.text_edits);
        let position_relations = if named.is_some()
            && installed.branch.is_none()
            && historical.is_none()
            && crate::exec_core::collaborative::enabled(plan)
        {
            reader
                .read(|s| {
                    commonfabric_core_store::sequencer::text::position_relations(
                        s,
                        plan.header.lineage,
                        plan.relations.keys().copied(),
                    )
                })
                .ok()?
        } else {
            Default::default()
        };
        let posting_query = named.as_ref().and_then(|n| n.posting_query);
        let mut pending_search = None;
        let mut loaded = None;

        let mut lenders = Default::default();
        let (bindings, positions) = if let Some((view, image)) = &installed.branch {
            // A branch keeps the version that it was made with. Its rows are
            // also under the labels of the version that the instance runs now
            // (LIFE-100).
            restricted = reader
                .read(|snapshot| {
                    let mut restricted = BTreeMap::new();
                    if let Some(owner) = snapshot.instance(Id::from_bytes(instance))? {
                        for (&relation, def) in &plan.relations {
                            if def.scope != Scope::PerSession
                                && let Some(readers) = owner_readers(
                                    snapshot,
                                    &owner,
                                    relation,
                                    &mut store,
                                    &mut dependencies,
                                )?
                            {
                                restricted.insert(relation, readers);
                            }
                        }
                    }
                    Ok(restricted)
                })
                .ok()?;
            // The store offers checked point reads on a branch. Enumerate
            // candidates from the retained base and the staged overlay keys.
            let mut base = reader
                .read(|s| {
                    let relations = stored_relations(s);
                    commonfabric_core_store::log::rebuild_at_batch(
                        s,
                        head.generation,
                        view.base_batch,
                        &relations,
                    )
                })
                .ok()?;
            for (key, rows) in &mut base {
                rows.retain(|_, row| owns(key.relation, row.owner));
            }
            let core = self.core?;
            let branch =
                commonfabric_core_store::history::Branch::open(core.store(), actor, view.branch_id)
                    .ok()?;
            context::public_base(&branch, core.store(), plan, &mut base, |k, r| {
                collect(k, r.into())
            })?;
            let mut keys = base
                .iter()
                .flat_map(|(&key, rows)| rows.keys().map(move |&id| (key, id)))
                .collect::<std::collections::BTreeSet<_>>();
            let lineage = plan.header.lineage;
            let candidates = image.candidates.iter();
            let candidates = candidates.map(|&(owner, number, id)| (owner, RelationId(number), id));
            let written = candidates.chain(image.edits.owned(lineage));
            keys.extend(
                written
                    .filter(|&(owner, relation, _)| {
                        plan.relations.contains_key(&relation) && owns(relation, owner)
                    })
                    .map(|(_, relation, id)| (RelationKey { lineage, relation }, id)),
            );
            branch_keys = Some(keys.clone());
            complete.extend(plan.relations.keys());
            let clearance = crate::describe::clearance_at(actor, &store, time, limit);
            let mut reader = branch.reader(core.store(), actor, &clearance).ok()?;
            contextual = context::read(
                core.store(),
                &branch,
                installed,
                &store,
                &mut reader,
                keys,
                |key, row| collect(key, row.into()),
            )?;
            let bindings = core
                .bindings_at(actor, Id::from_bytes(instance), view.base_batch)
                .ok()?;
            if configured && inputs::member_input(plan).is_some() {
                member_branch = Some(branch);
            }
            // The installation describes the plan of the main line. The branch can
            // have another one (LIFE-21).
            if configured
                && core.store().active_plan(plan.header.lineage).ok()? != Some(installed.hash)
                && let Some(lock) = &installed.lock
            {
                let lock = PlanLock::parse(std::str::from_utf8(lock).ok()?).ok()?;
                let id = Id::from_bytes(instance);
                let inputs = crate::exec_core::install::branch_columns(
                    core.store(),
                    plan,
                    &lock,
                    id,
                    &bindings,
                );
                branch_ui = Some(Ui::with_inputs(inputs.ok()?));
            }
            let position = view.event_count as u64;
            (
                bindings,
                Positions {
                    space: position,
                    user: Some(position),
                },
            )
        } else {
            let granted = peer.is_some_and(|p| p.verified.has_read_grant());
            loaded = named.and_then(|mut named| {
                if peer.is_none() {
                    named = named.scanning();
                }
                named = reader
                    .read(|snapshot| {
                        Ok(named.over_stored_indexes(|relation| {
                            let key = RelationKey {
                                lineage: plan.header.lineage,
                                relation,
                            };
                            snapshot.has_indexes(key, &plan.relations[&relation])
                        }))
                    })
                    .ok()?;
                // A lineage-wide index cannot page past a sibling's rows.
                if !other_owners.is_empty() {
                    return None;
                }
                named.include_positions(&position_relations);
                let mut load = cursor::loaded(
                    plan,
                    installed.lock.as_deref(),
                    named,
                    ui.and_then(|u| u.inputs.as_deref()),
                )?;
                // Configured rows can carry author IDs in place of directory owners.
                if configured
                    && load
                        .seeks
                        .iter()
                        .any(|(r, _)| plan.relations[r].scope == Scope::PerUser)
                {
                    return None;
                }
                // A grant for another space can acquire a Home fallback
                // after loading. Keep the row labels for that clearance check.
                if (!load.seeks.is_empty() || load.search.is_some())
                    && delegated.is_none()
                    && granted
                {
                    return None;
                }
                if !root_read && !cursor::bounded(granted, || cursor::admits_every_class(&store)) {
                    // Keep every other relation subject to the projection's
                    // admission checks when the peer has a restricted scope.
                    if configured
                        || !load.referenced.is_empty()
                        || load.windows.is_empty() && load.search.is_none() && load.seeks.is_empty()
                    {
                        return None;
                    }
                    load.scanned
                        .extend(plan.relations.keys().copied().filter(|r| {
                            !load.windows.contains_key(r)
                                && load.search.is_none_or(|(_, id)| id != *r)
                                && !load.seeks.iter().any(|(id, _)| id == r)
                        }));
                }
                Some(load)
            });
            if let Some(loaded) = &loaded {
                let _ = scanned.set(loaded.scanned.clone());
            }
            let bindings = reader
                .read(|snapshot| {
                    let id = Id::from_bytes(instance);
                    let mut bindings = if let Some(initial) = initial {
                        initial
                    } else if let Some(child) = snapshot.instance(id)? {
                        let bindings = snapshot.authenticated_bindings(child)?;
                        if let Some(live) = self.live {
                            live.with_space_engine(|engine| {
                                engine.track_directory_instance(child, &bindings);
                                Ok(())
                            })
                            .map_err(|_| {
                                commonfabric_core_store::binding::Error::Format(
                                    "Missing space engine",
                                )
                            })?;
                        }
                        bindings
                    } else {
                        snapshot.bindings(id)?
                    };
                    lenders = inputs::lenders(plan, &bindings);
                    let relations = snapshot.relations();
                    for (&relation, def) in &plan.relations {
                        if def.scope == Scope::PerSession {
                            continue;
                        }
                        let key = RelationKey {
                            lineage: plan.header.lineage,
                            relation,
                        };
                        // A release can introduce a relation before it has any rows.
                        if !relations.contains(&key)
                            && self.core.is_some_and(|core| {
                                commonfabric_core_exec::space_instance::following::release_bytes(
                                    core.store(),
                                    installed.hash,
                                )
                                .is_ok_and(|r| r.is_some())
                            })
                        {
                            continue;
                        }
                        let collection = inputs::collection_owner(
                            snapshot,
                            (id, installed.hash, plan, &lenders),
                            relation,
                            &mut bindings,
                            Some(&store),
                            |hash| declared(snapshot, hash),
                            |source| self.core.is_some_and(|c| c.live_instance(source)),
                        )
                        .inspect_err(|error| {
                            if let commonfabric_core_store::binding::Error::Format(why) = error {
                                let what = event::Lack::Unread(why);
                                self.report_refused((instance, installed), (relation, None), what);
                            }
                        })?;
                        let collection = collection.map(|lender| {
                            dependencies.extend(lender.suppliers);
                            borrowed.insert(relation, lender.instance);
                            lender.instance
                        });
                        if let Some(id) = collection
                            && let Some(owner) = snapshot.instance(Id::from_bytes(id))?
                            && let Some(readers) = owner_readers(
                                snapshot,
                                &owner,
                                relation,
                                &mut store,
                                &mut dependencies,
                            )?
                        {
                            restricted.insert(relation, readers);
                        }
                        // The event supplies all rows owned by a new instance.
                        if creation.is_some() && collection.is_none() {
                            continue;
                        }
                        // A collection bound from another instance is
                        // loaded for every request.
                        if let Some(loaded) = &loaded
                            && !loaded.scan(relation, collection.is_some())
                        {
                            if let Some((query, r)) = loaded.search
                                && r == relation
                            {
                                if let Some(site) = ExecSpaceCore::directory_site(
                                    snapshot,
                                    plan,
                                    installed.hash,
                                    query,
                                )? && snapshot
                                    .next_expiry(key, i64::MIN)?
                                    .is_none_or(|end| end >= time as i64)
                                {
                                    if site.scan_only {
                                        complete.insert(relation);
                                        for row in relation_rows(snapshot, key, &|row, field| {
                                            belongs(key, row, field)
                                        })? {
                                            collect(key, row);
                                        }
                                    }
                                    pending_search = Some((query, site));
                                } else {
                                    // An unpublished site or uncollected expiry cannot
                                    // supply the live statistics for this snapshot.
                                    complete.insert(relation);
                                    for row in relation_rows(snapshot, key, &|row, field| {
                                        belongs(key, row, field)
                                    })? {
                                        collect(key, row);
                                    }
                                }
                                continue;
                            }
                            if loaded.seeks.iter().any(|(r, _)| *r == relation) {
                                let scope = row_scope(instance, actor, def.scope);
                                for &(r, index) in &loaded.seeks {
                                    if r == relation {
                                        let classes = snapshot.projection_classes(
                                            key,
                                            commonfabric_core_store::schema::Index::Declared(
                                                index.0,
                                            ),
                                            time as i64,
                                            scope,
                                        )?;
                                        seeks.insert((r, index), classes);
                                    }
                                }
                                let position =
                                    snapshot.seek_append_position(key, scope, time as i64)?;
                                append_positions.insert(relation, position);
                                continue;
                            }
                            // A window reads the rows at the start of its
                            // index, where those answer as the relation does.
                            let window = loaded.windows.get(&relation);
                            let Some(window) = window else {
                                if !loaded.appends.contains(&relation) {
                                    continue;
                                }
                                // An event that only appends reads the first
                                // free position. Rows that have no position,
                                // or that expire, are loaded to find it.
                                let owner = owner(instance, principal, def.scope);
                                let kept = self.core.and_then(|core| {
                                    let sequencing = &self.application.sequencing;
                                    sequencing.position(core.store(), key, owner)
                                });
                                let partition = if def.scope == Scope::PerSpace {
                                    0
                                } else {
                                    partition
                                };
                                let position = match kept {
                                    Some(position) => Some(position),
                                    None => snapshot.append_position(key, &owner, partition)?,
                                };
                                if let Some(position) = position {
                                    append_positions.insert(relation, position);
                                    continue;
                                }
                                complete.insert(relation);
                                for row in relation_rows(snapshot, key, &|row, field| {
                                    belongs(key, row, field)
                                })? {
                                    collect(key, row);
                                }
                                continue;
                            };
                            // The equality input can belong to a later
                            // singleton. Resolve it after binding all inputs.
                            pending_windows.push((key, window.clone()));
                            continue;
                        }
                        complete.insert(relation);
                        let wanted: &Wanted<'_> = &|row, field| {
                            collection.map_or_else(
                                || belongs(key, row, field),
                                |source| row.owner == source,
                            )
                        };
                        for mut row in relation_rows(snapshot, key, wanted)? {
                            if collection.is_some() {
                                row.owner = instance;
                            }
                            collect(key, row);
                        }
                    }
                    Ok(bindings)
                })
                .ok()?;
            (
                bindings,
                Positions {
                    space: head.space_position,
                    user: Some(*head.partitions.get(&partition).unwrap_or(&0)),
                },
            )
        };
        let mut viewer_role = self.core.and_then(|c| c.role(actor));
        // A reference shows the role its session may use in the other space.
        if let (Some(Capture::Provider), Some(peer)) = (&self.capture, peer) {
            viewer_role = viewer_role.map(|role| role.min(peer.verified.cap()));
        }
        let mut policy = BrowserPolicy {
            viewer_role,
            instance,
            partition,
            time,
            position: store.position(),
            access: commonfabric_core_exec::cfc::Access {
                limit: limit.cloned(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut mount_members = None;
        // Current authority gates the read. Only the signed display uses
        // the role and ordered entries from the render batch.
        if policy.viewer_role.is_some_and(|role| role.can_read())
            && peer.is_none_or(|p| p.verified.cap().can_read())
        {
            let prior = historical
                .as_ref()
                .and_then(|r| r.state.prior_members.as_ref());
            if let Some(members) = prior {
                let role = members.me(actor)?.role;
                if !role.can_read() {
                    return None;
                }
                policy.viewer_role = Some(role);
            }
            let members = prior.unwrap_or(self.core?.store().members());
            if plan.reads_space_members() {
                policy.space_members = members.snapshot()?.into_iter().map(Into::into).collect();
            } else {
                // Keep the authorized relation local until a selected child needs it.
                mount_members = Some(members.clone());
            }
        }
        let clearance = crate::describe::clearance_at(actor, &store, time, limit);
        let grant = delegated.zip(peer).map(|(person, peer)| {
            let members = SpaceRoles::new(self.store.members());
            peer.verified
                .reading_as(person, self.application.space_id, &members)
        });
        let as_person = grant.as_ref().map(|grant| {
            let principal = commonfabric_core_kernel::make_principal(time, &grant.facts);
            commonfabric_core_kernel::Clearance::new(
                &principal,
                &[],
                store.position(),
                grant.limit.as_ref(),
            )
        });
        // A subscription and its preview carry the labels through to the
        // display. Use the evaluator's delivery mode for both readers.
        let (clearance, as_person) =
            if matches!(self.capture, Some(Capture::Window(_) | Capture::Preview)) {
                (
                    clearance.for_labeled_delivery(),
                    as_person.map(commonfabric_core_kernel::Clearance::for_labeled_delivery),
                )
            } else {
                (clearance, as_person)
            };
        // The page that reads the root can hold a grant for its person's home alone,
        // and such a grant does not extend to the rows of this space.
        let home_only = root_read
            && delegated.is_none()
            && peer.is_some_and(|peer| peer.verified.has_read_grant());
        let label_of = |shape: &FactoredLabel| {
            if home_only && !clearance.allows(shape) {
                return Some(nobody());
            }
            bindings::portable(shape)
        };
        // Skip queries operate on the visible set before windowing. The rows
        // left out here still refuse a query that needs the whole collection.
        // Keep exact queries and invocation inputs intact for their release check.
        let mut withheld = Vec::new();
        if skip {
            let mut visible = Vec::new();
            for row in rows {
                let class = store
                    .dictionary()
                    .resolve(store.label(row.row.labels.existence)?)
                    .ok()?;
                if !plan.relations[&row.relation].allow_skip
                    || clearance.allows(class)
                    || as_person
                        .as_ref()
                        .is_some_and(|person| person.allows(class))
                {
                    visible.push(row);
                } else if !row.expired(time) {
                    let key = commonfabric_core_exec::RowKey {
                        relation: row.relation,
                        id: Id::from_bytes(row.row.id),
                    };
                    withheld.push((key, ()));
                }
            }
            rows = visible;
        }
        // The values of the inputs keep their labels, so the limits apply to those.
        let readers = [Some(actor), delegated].into_iter().flatten();
        let readers: Vec<_> = readers
            .map(|reader| crate::describe::clearance_at(reader, &store, time, None))
            .collect();
        let admits = |label: &FactoredLabel| readers.iter().any(|reader| reader.allows(label));
        let mut references = inputs::References::new();
        for (&input, binding) in &bindings {
            if let Source::Reference(edge) = &binding.source {
                dependencies.insert(edge.instance);
                // Resolving a reference can intern joins and bind row deadlines.
                // Keep that dictionary private to this projection.
                publication = None;
                let live = self.live?;
                let peer = peer?;
                if installed.branch.is_some()
                    || !root_read && (peer.session.acts_for || !peer.verified.unrestricted())
                {
                    return None;
                }
                let mut reference = reader
                    .read(|snapshot| {
                        let plan = |hash| declared(snapshot, hash);
                        inputs::reference(snapshot, &mut store, binding, plan, |id| {
                            live.core.live_instance(id)
                        })
                    })
                    .ok()??;
                dependencies.extend(reference.role_lenders.iter().map(|id| *id.as_bytes()));
                let label = reference
                    .label(&did(&actor.0))
                    .filter(|_| !reference.expired(policy.time));
                if root_read {
                    // Only a wish that reads this field goes without it.
                    if label.is_none_or(|label| home_only && !clearance.allows(&label)) {
                        reference.withhold()?;
                    }
                } else if !label.is_some_and(|label| admits(&label)) {
                    return None;
                }
                references.insert(input, reference);
            } else {
                inputs::readable(binding, &store, admits, || {
                    let Some(lock) = inputs::stored_lock(installed.lock.as_deref()) else {
                        return false;
                    };
                    let columns = input_columns(plan, &lock, &bindings);
                    inputs::keeps_readers(plan, columns.as_ref().and_then(|c| c.get(&input)))
                })?;
            }
        }
        let uses_roles = !configured && inputs::uses_roles(plan);
        let roles = if uses_roles && installed.branch.is_some() {
            // A branch keeps its rows at the base. Access to those rows follows
            // the live role, including a removal since the branch was made.
            let id = Id::from_bytes(instance);
            let roles = reader
                .read(|s| {
                    stored_roles(
                        s,
                        &self.application.plans,
                        installed,
                        id,
                        &mut store,
                        |provider| {
                            dependencies.insert(provider);
                        },
                    )
                })
                .ok()?;
            inputs::people(roles)
        } else if uses_roles {
            let lock = inputs::role_lock(plan, installed.lock.as_deref());
            let lock = lock.as_ref();
            let id = Id::from_bytes(instance);
            let present = reader
                .read(|s| inputs::Present::stored(s, plan, lock, id, &bindings, &lenders))
                .ok()?;
            inputs::roles_with_references(plan, &bindings, &present, &references, Some(&store))
        } else {
            BTreeMap::new()
        };
        if matches!(
            self.capture,
            Some(Capture::Provider | Capture::Member | Capture::Root)
        ) || creation.is_some()
        {
            // The actor can read this instance through another one before they
            // open it. Resolve the same policy classes on this read snapshot
            // alone. The reader gets portable labels, and no class number.
            let principal = did(&actor.0);
            for definition in plan.policies.values() {
                // A configured page has no roster here. Binding its policies
                // below still requires every audience to resolve.
                if let Ok(shape) = crate::exec_core::audience(definition, &principal, &roles) {
                    store.stage_class(&shape.try_into().ok()?).ok()?;
                }
            }
        }
        if uses_roles {
            inputs::bind_roster(plan, &roles, &mut policy, &store, actor)?;
        } else if let Some(ui) = branch_ui.as_ref().or(ui) {
            ui.bind(plan, &mut policy, &store, actor)?;
        } else if root_read
            || inputs::uses_principal(plan)
            || plan.policies.values().any(|p| {
                p.authorized_writers.is_some()
                    || p.authorship.is_some()
                    || p.represented_principal.is_some()
                    || p.integrity != IntegrityExpr::None
            })
        {
            Ui {
                inputs: None,
                edits: Default::default(),
                named: Default::default(),
                returned: Default::default(),
            }
            .bind(plan, &mut policy, &store, actor)?;
        }
        let mut whole = WholeRows::default();
        if self.wanted.is_some()
            && let Some(lock) = inputs::stored_lock(installed.lock.as_deref())
        {
            let singletons: std::collections::BTreeSet<_> = cursor::singletons(plan, &lock)
                .map(|(_, _, relation, _)| relation)
                .collect();
            let stored = rows.iter().filter(|r| singletons.contains(&r.relation));
            whole.stored = stored.cloned().collect();
        }
        if !configured || (!bindings.is_empty() && policy.inputs.is_empty()) {
            bind_resolved_inputs(
                plan,
                installed.lock.as_deref(),
                &mut policy,
                &bindings,
                &references,
                &mut rows,
                &labels.public(),
            )?;
        }
        if configured {
            let held = |key: RelationKey, id: &[u8; 32]| {
                // A viewer reads their own row, so only a shared row can be
                // held and absent from `rows`.
                if rows.iter().any(|row| row.relation == key.relation) {
                    return Ok(true);
                }
                if plan.relations[&key.relation].scope == Scope::PerUser {
                    return Ok(false);
                }
                if let Some(keys) = &branch_keys {
                    return Ok(keys.contains(&(key, *id)));
                }
                if let Some(render) = &historical {
                    let rows = render.state.rows.get(&key);
                    return Ok(rows.is_some_and(|rows| rows.contains_key(id)));
                }
                Ok(reader.read(|s| Ok(s.get(key, id)?.is_some()))?)
            };
            let missing = crate::exec_core::missing_singletons(
                &self.application.identity,
                plan,
                &policy,
                &crate::exec_core::bound_columns(&policy.inputs, &bindings),
                actor,
                &store,
                held,
            )
            .ok()?;
            rows.extend(missing);
        }
        let external_fields = references
            .keys()
            .map(|id| policy.inputs.get(id).cloned())
            .collect::<Option<std::collections::BTreeSet<_>>>()?;
        if !seeks.is_empty() || pending_search.is_some() {
            let peer = peer?;
            let viewer = cursor::Viewer {
                store: &store,
                clearance: &clearance,
                has_read_grant: peer.verified.has_read_grant(),
                grant: as_person.as_ref(),
            };
            for relation in seeks
                .keys()
                .map(|&(relation, _)| relation)
                .chain(pending_search.iter().map(|(_, site)| site.relation))
            {
                let key = RelationKey {
                    lineage: plan.header.lineage,
                    relation,
                };
                if !reader
                    .read(|s| {
                        viewer.projection_admitted(
                            s,
                            key,
                            row_scope(instance, actor, plan.relations[&relation].scope),
                            &plan.relations[&relation],
                        )
                    })
                    .ok()?
                {
                    return None;
                }
            }
        }
        let mut grouped_labels = vec![];
        let mut withheld_membership = Vec::new();
        for (key, window) in pending_windows {
            let relation = window.relation;
            let scope = row_scope(instance, actor, plan.relations[&relation].scope);
            let peer = peer?;
            let viewer = cursor::Viewer {
                store: &store,
                clearance: &clearance,
                has_read_grant: peer.verified.has_read_grant(),
                grant: as_person.as_ref(),
            };
            let prefix = cursor::prefix(plan, &window, &policy, &rows, &viewer);
            let wanted: &Wanted<'_> = &|row, field| belongs(key, row, field);
            let selected = reader
                .read(|snapshot| {
                    if configured {
                        if plan.relations[&relation].scope == Scope::PerSpace
                            && let Some(prefix) = prefix
                            && let Some(found) = self.application.pages.borrow().public_page(
                                snapshot,
                                key,
                                &window,
                                time as i64,
                                &prefix,
                            )?
                        {
                            return Ok(Some(found.into_iter().map(Into::into).collect()));
                        }
                        return relation_rows(snapshot, key, wanted).map(Some);
                    }
                    if !viewer.projection_admitted(
                        snapshot,
                        key,
                        scope,
                        &plan.relations[&relation],
                    )? {
                        // A grant outside this space requires actor clearance only
                        // if Home supplies a fallback. Let the full load decide.
                        if viewer.has_read_grant && viewer.grant.is_none() {
                            return relation_rows(snapshot, key, wanted).map(Some);
                        }
                        return Ok(None);
                    }
                    if let Some(prefix) = prefix
                        && let Some(found) = cursor::window_rows(
                            snapshot,
                            &viewer,
                            key,
                            &window,
                            time as i64,
                            scope,
                            &prefix,
                        )?
                    {
                        if let Some(first) = &window.first {
                            for id in snapshot.projection_classes(
                                key,
                                first.grouped,
                                time as i64,
                                scope,
                            )? {
                                grouped_labels.push((relation, id));
                            }
                        }
                        return Ok(Some(found.into_iter().map(Into::into).collect()));
                    }
                    // Strict scans observe every live row's existence.
                    // The owner index carries exactly that label. Let the
                    // evaluator observe a withheld membership without
                    // decoding any row from the withheld class.
                    if let Some(class) =
                        viewer.withheld_membership(snapshot, key, scope, time as i64)?
                    {
                        withheld_membership.push((relation, class));
                        return Ok(Some(vec![]));
                    }
                    relation_rows(snapshot, key, wanted).map(Some)
                })
                .ok()??;
            rows.extend(
                selected
                    .into_iter()
                    .filter(|row| belongs_to_read(key, row))
                    .map(|row| ConfirmedRow { relation, row }),
            );
        }
        // The walk answers every reference in these stored rows. Values that
        // arrive later from the tab can name other rows and need a full scan.
        let mut stored_targets = std::borrow::Cow::Borrowed(&complete);
        if let Some(loaded) = &loaded
            && !loaded.referenced.is_empty()
        {
            let followed = reader
                .read(|s| {
                    // A release can introduce a relation that has no table yet.
                    let stored = s.relations();
                    let positions = |current: &ConfirmedRow| {
                        if !position_relations.contains(&current.relation) {
                            return Ok(Vec::new());
                        }
                        let key = RelationKey {
                            lineage: plan.header.lineage,
                            relation: current.relation,
                        };
                        commonfabric_core_store::sequencer::text::position_neighbors(
                            s,
                            key,
                            current.row.id,
                        )
                    };
                    loaded.include_references(&mut rows, positions, |relation, id| {
                        let key = RelationKey {
                            lineage: plan.header.lineage,
                            relation,
                        };
                        if !stored.contains(&key) {
                            return Ok(None);
                        }
                        let row = match &historical {
                            Some(render) => render
                                .state
                                .rows
                                .get(&key)
                                .and_then(|rows| rows.get(id))
                                .cloned(),
                            None => s.get(key, id)?,
                        };
                        Ok(row.map(Into::into).filter(|row| belongs_to_read(key, row)))
                    })
                })
                .ok()?;
            if !followed {
                // A long chain is cheaper to scan. Retry the full projection
                // with every normal admission check.
                drop(reader);
                return self
                    .project_with(actor, peer, instance, installed, skip, labels, None, limit);
            }
            stored_targets.to_mut().extend(&loaded.referenced);
        }
        reader
            .read(|s| layout::fit_earlier_plan(plan, s, &mut rows))
            .ok()?;
        if configured || installed.branch.is_some() {
            crate::exec_core::columns::defaults(plan, &mut rows).ok()?;
        } else if !plan.interface.field_scopes.is_empty() {
            reader
                .read(|s| crate::exec_core::columns::flags(s, plan, &principal, &mut rows))
                .ok()?;
            // The tab that merges the branch cannot supply the writer's fields.
            if !self.replaying
                && let (Some(peer), Some(core)) = (peer, self.core)
            {
                let flags = peer.columns.lock().ok()?;
                for row in &mut rows {
                    for (field, scope) in &plan.interface.field_scopes {
                        if *scope == Scope::PerSession
                            && row.relation == field.relation
                            && let Some(value) = flags.columns.get(&(
                                core.space_id(),
                                instance,
                                installed.hash,
                                row.row.id,
                                field.clone(),
                            ))
                        {
                            crate::exec_core::columns::place(field, &mut row.row, value);
                        }
                    }
                }
            }
        }
        if let Some(wanted) = self.wanted {
            for relation in wanted(&policy) {
                // The page has read these in part, from another instance or under
                // the labels of another plan.
                if loaded
                    .as_ref()
                    .is_some_and(|load| !load.scan(relation, false))
                    || borrowed.contains_key(&relation)
                    || restricted.contains_key(&relation)
                    || withheld.iter().any(|(key, ())| key.relation == relation)
                    || !inputs::gives_values(relation, &policy.inputs, &bindings)
                {
                    continue;
                }
                // One row more than a page can have says that the list is too long.
                let read = rows.iter().filter(|r| r.relation == relation);
                let read = read.take(MAX_ROWS + 1).cloned();
                whole.rows.insert(relation, read.collect());
            }
        }
        let local = if installed.branch.is_some() && installed.ui.is_some() && skip {
            // The choice of rows for prediction knows only the labels of `plan`.
            bindings::local_rows(plan, &policy, &rows, |entry| {
                !restricted.contains_key(&entry.relation)
            })
        } else if installed.branch.is_none() && skip && configured && installed.ui.is_some() {
            // Pin candidates before materialization consumes the page. The
            // checked page then says which of them the viewer gets.
            rows.iter()
                .filter(|entry| {
                    self.windows
                        .is_some_and(|keys| keys.contains(&entry.relation))
                        && entry.row.partition == 0
                        && cursor::local_fields(plan, entry.relation)
                })
                .cloned()
                .map(|mut entry| {
                    // A read through an index has the classes of its indexes.
                    // No browser gets them, and a read of all rows omits them.
                    entry.row.visibility.clear();
                    entry
                })
                .collect()
        } else {
            vec![]
        };
        labels.advance_positions(store.position()).ok()?;
        let mut classes = BTreeMap::new();
        for &id in policy
            .bindings
            .values()
            .chain(withheld_membership.iter().map(|(_, id)| id))
        {
            let shape = cursor::resolved_class(&store, id)?;
            classes.insert(id, labels.intern(label_of(shape)?).ok()?);
        }
        let mut handles = Vec::new();
        let mut pins = BTreeMap::new();
        // A window adds the periods of the views that its template can show, and
        // a read of the root those of the exports that it uses.
        let mut provider_expiry =
            if matches!(self.capture, Some(Capture::Window(_) | Capture::Root)) {
                ProviderExpiry::default()
            } else {
                ProviderExpiry::plan(plan, policy.time)
            };
        if root_read || self.store.copied().is_some() {
            provider_expiry.include(inputs::reference_expiry(&references, policy.time));
        }
        for row in &rows {
            provider_expiry.include(ProviderExpiry::row(row.row.expiry, policy.time));
            // Class validation already visits the loaded rows. Record only
            // candidates for typed edge resolution on this same pass.
            let indexed = self
                .windows
                .is_some_and(|keys| keys.contains(&row.relation));
            if indexed || !configured && !plan.interface.requires.is_empty() {
                let targets = crate::exec_core::targets(&row.row.fields);
                if !targets.is_empty() {
                    if indexed {
                        pins.insert(
                            (
                                RelationKey {
                                    lineage: plan.header.lineage,
                                    relation: row.relation,
                                },
                                row.row.id,
                            ),
                            targets,
                        );
                    }
                    if !configured && !plan.interface.requires.is_empty() {
                        handles.push(commonfabric_core_exec::RowKey {
                            relation: row.relation,
                            id: Id::from_bytes(row.row.id),
                        });
                    }
                }
            }
            let row = &row.row;
            for &id in row
                .field_labels
                .values()
                .chain([&row.labels.existence, &row.labels.derived])
            {
                if let std::collections::btree_map::Entry::Vacant(slot) = classes.entry(id) {
                    let shape = cursor::resolved_class(&store, id)?;
                    let label = label_of(shape)?;
                    if id == 0 && label != Default::default() {
                        return None;
                    }
                    slot.insert(labels.intern(label).ok()?);
                }
            }
        }
        // A branch keeps the references that its rows had, but makes no others. So
        // the store of the space has each of them.
        let patterns = pattern::extract(&mut reader, plan, &mut rows)?;
        // A projection that reads fields after ranking still needs its
        // source rows. It can use the same postings as a mounted template
        // when the stored collection is complete and unmodified. Live postings
        // can omit rows that matched at the signed render batch (CLIENT-72).
        let mut mounted = MountedSearch::default();
        let template = skip && installed.ui.is_some();
        if (template || posting_query.is_some() && pending_search.is_none())
            && installed.branch.is_none()
            && historical.is_none()
        {
            for (&query, def) in &plan.queries {
                if !template && Some(query) != posting_query {
                    continue;
                }
                let Some(candidate) =
                    commonfabric_core_exec::eval::postings::Site::new(plan, def, 0)
                else {
                    continue;
                };
                let relation = candidate.relation;
                let source = &plan.relations[&relation];
                if !matches!(source.source, RelationSource::Stored)
                    || source.allow_skip
                    || borrowed.contains_key(&relation)
                    || loaded
                        .as_ref()
                        .is_some_and(|load| !load.scan(relation, false))
                    || !cursor::local_fields(plan, relation)
                    || external_fields
                        .iter()
                        .any(|field| field.relation == relation)
                {
                    continue;
                }
                let owners = rows
                    .iter()
                    .filter(|r| r.relation == relation)
                    .map(|r| r.row.owner)
                    .collect::<std::collections::BTreeSet<_>>();
                if owners.is_empty() {
                    continue;
                }
                let key = RelationKey {
                    lineage: plan.header.lineage,
                    relation,
                };
                if let Some(site) = reader
                    .read(|snapshot| {
                        if snapshot
                            .next_expiry(key, i64::MIN)?
                            .is_some_and(|end| end < time as i64)
                        {
                            return Ok(None);
                        }
                        ExecSpaceCore::directory_site(snapshot, plan, installed.hash, query)
                    })
                    .ok()?
                {
                    mounted.sites.insert(query, site.for_owners(owners));
                }
            }
        }
        let mut provider_rows = None;
        let mut preview_rows = None;
        if let Some(capture) = &self.capture
            && references.is_empty()
            && restricted.is_empty()
            && patterns.is_empty()
            && grouped_labels.is_empty()
            && withheld_membership.is_empty()
            && withheld.is_empty()
            && plan.interface.requires.is_empty()
            && plan.rules.is_empty()
            && plan.inputs.values().all(|d| d.wish.is_none())
        {
            match capture {
                Capture::Window(_) | Capture::Member | Capture::Root => {}
                Capture::Provider => provider_rows = Some(rows.clone()),
                Capture::Preview => {
                    let directory = self.application.directory.upgrade()?;
                    preview_rows = Some(subscription::PreviewRows::capture(
                        &rows,
                        &complete,
                        &policy,
                        &directory.preview_bytes,
                    )?);
                }
            }
        }
        #[cfg(feature = "measure")]
        super::measurement::record(super::measurement::Observation::Rows(rows.len()));
        let session = BrowserSession {
            principal: did(&principal),
            id: peer.map_or_else(Vec::new, |p| p.id.to_vec()),
        };
        // A self-contained page can be decoded and updated entirely on
        // the engine worker. Composed sources need the host's live turns.
        let direct = matches!(self.capture, Some(Capture::Window(_)))
            && installed.branch.is_none()
            && historical.is_none()
            && self.application.directory.is_served()
            && delegated.is_none()
            && references.is_empty()
            && restricted.is_empty()
            && patterns.is_empty()
            && grouped_labels.is_empty()
            && withheld_membership.is_empty()
            && withheld.is_empty()
            && pending_search.is_none()
            && mounted.sites.is_empty()
            && plan.interface.requires.is_empty()
            && plan.rules.is_empty()
            && plan.sub_plans.is_empty()
            && plan.inputs.values().all(|d| d.wish.is_none())
            && plan.relations.values().all(|r| {
                r.scope == Scope::PerSpace
                    && r.fields
                        .values()
                        .all(|f| f.storage != StorageClass::CollaborativeText)
            })
            && inputs::member_input(plan).is_none()
            && rows.len() <= 4096;
        let mut requests = None;
        let (page, world, origins, home_inputs) = if direct {
            (
                Some(crate::exec_core::window::Inputs {
                    rows,
                    stored_targets: stored_targets.into_owned(),
                    classes: std::mem::take(&mut classes),
                }),
                World::default(),
                Default::default(),
                BTreeMap::new(),
            )
        } else {
            let (caller, _) = policy.session(&session, 0, labels).ok()?;
            // A delegated page can also find rows within the grant's limit.
            let own = caller.clearance();
            let effective = grant
                .as_ref()
                .map(|g| own.or_as(&g.facts, g.limit.as_ref()));
            let missing = client::MissingTarget::Gone {
                loaded: &|r| stored_targets.contains(&r),
                reader: effective.as_ref().unwrap_or(own),
            };
            let mut world = client::materialize_restricted(
                &policy,
                plan,
                rows,
                labels,
                &classes,
                missing,
                |world, labels| {
                    for (&relation, readers) in &restricted {
                        readers.restrict(relation, world, labels)?;
                    }
                    for (relation, id) in grouped_labels {
                        let value = labels
                            .intern(bindings::portable(cursor::resolved_class(&store, id)?)?)
                            .ok()?;
                        let joined = labels
                            .join_ids(world.existence.get(&relation)?, &value)
                            .ok()?;
                        world.existence.insert(relation, joined);
                    }
                    for (relation, class) in withheld_membership {
                        let label = labels
                            .join_ids(world.existence.get(&relation)?, &classes[&class])
                            .ok()?;
                        world.existence.insert(relation, label);
                    }
                    Some(())
                },
            )
            .ok()?;
            inputs::apply_references(plan, &references, &did(&actor.0), &mut world, labels)?;
            *world.omitted = withheld.into_iter().collect();
            world.append_positions = append_positions.into_iter().collect();
            let mut origins = pattern::Origins::default();
            for item in patterns {
                item.restore(plan, &mut world, &mut origins, &store, labels)?;
            }
            inputs::attach(plan, &policy, &mut world)?;
            if installed.branch.is_none() {
                use crate::exec_core::collaborative;
                let mut timed = None;
                let fields: Vec<_> = world.text.keys().cloned().collect();
                for key in fields {
                    let field = collaborative::field(plan, &key);
                    if external_fields.contains(&FieldUse {
                        relation: key.0.relation,
                        field: key.1,
                    }) || borrowed.contains_key(&key.0.relation)
                    {
                        continue;
                    }
                    if historical.is_some() {
                        // A signed page holds its own offsets. Current positions
                        // can refer to rows outside its historical image.
                        let state = reader
                            .read(|s| {
                                commonfabric_core_exec::runtime::collaborative::durable::load(
                                    s, field, text_edits,
                                )
                            })
                            .ok()?;
                        world.text.insert(key, state);
                    } else {
                        reader
                            .read(|s| {
                                collaborative::restore_field(
                                    &mut world, plan, &store, s, field, labels, &mut timed,
                                    text_edits,
                                )
                            })
                            .ok()?;
                    }
                }
            }
            crate::exec_core::composition::Frame::prepare(plan, &mut world, labels).ok()?;
            if let Some(id) = self.core.map(|c| c.space_id()) {
                world.wishes.reset(id);
            }
            if plan
                .rules
                .keys()
                .any(|&id| plan.response_field(id).is_some())
            {
                let host = std::rc::Rc::new(Requests::new(
                    &installed.plan.verified(),
                    &policy,
                    &store,
                    &caller,
                    &self.application.effects,
                    self.core.map(|core| {
                        let roles = SpaceRoles::new(core.store().members());
                        let session = peer
                            .filter(|peer| peer.session.principal == actor)
                            .map(|peer| &peer.verified);
                        let mut askers =
                            Askers::of(actor, session, core.space_id(), roles, self.began);
                        askers.payer.unattended = self.unattended;
                        askers
                    }),
                ));
                provider_expiry.include(host.expiry());
                self.application
                    .effects
                    .bind_embeddings(plan, &mut world, labels);
                world.requests = Some(host.clone());
                // A branch sends no request (LIFE-21), so a view waits for a
                // response that the branch does not have.
                if installed.branch.is_some() {
                    host.wait_for_requests();
                } else {
                    requests = Some(host);
                }
            }
            let homes = &self.application.homes;
            let fallback = homes.attach(
                actor,
                reader_session.map(|p| &p.verified),
                plan,
                &installed.plan.parts.every(),
                &mut world,
            );
            // A bound input does not read its wish.
            let unbound = |id: &InputId| !policy.inputs.contains_key(id);
            provider_expiry.include(fallback.expiry(plan, unbound, policy.time));
            if plan.inputs.iter().any(|(input, slot)| {
                !policy.inputs.contains_key(input)
                    && slot
                        .wish
                        .as_ref()
                        .is_some_and(|wish| wish.source == WishSource::Home)
            }) {
                dependencies.insert(actor.0);
                if let Some(person) = fallback.person {
                    dependencies.insert(person.0);
                }
            }
            let home_inputs = if fallback.needs_binding() {
                let (caller, _) = policy.session(&session, 0, labels).ok()?;
                fallback
                    .bind(
                        &installed.plan.verified(),
                        &mut world,
                        &caller,
                        &self.application.identity,
                        labels,
                    )
                    .ok()?
            } else {
                BTreeMap::new()
            };
            // Only the authenticated root declaration can establish that an
            // optional local wish has no export. A denied read stays unavailable.
            if let (Some(live), Some(peer)) = (self.live, peer)
                && peer.read_access(live).is_some_and(|role| role.can_read())
            {
                for (&input, slot) in &plan.inputs {
                    let Some(wish) = &slot.wish else { continue };
                    if wish.source != WishSource::Space
                        || !matches!(plan.types[slot.ty.0 as usize], TypeDef::Optional { .. })
                        || world.inputs.contains_key(&input)
                    {
                        continue;
                    }
                    let root = match Offer::read(
                        &mut reader,
                        live,
                        installed.branch.as_ref(),
                        &wish.name,
                    )? {
                        Offer::NoRoot => {
                            world.wishes.no_root(live.core.space_id());
                            continue;
                        }
                        Offer::Missing(root) => root,
                        Offer::Other => continue,
                    };
                    world.wishes.no_export(installed.hash, input);
                    for (&q, query) in &plan.queries {
                        for param in &query.parameters {
                            if matches!(param.source,ParameterSource::Input{input:i} if i==input) {
                                world
                                    .query_parameters
                                    .entry((q, param.id))
                                    .or_insert_with(|| {
                                        commonfabric_core_exec::Datum::new(
                                            commonfabric_core_exec::Value::Undefined,
                                            labels.public(),
                                        )
                                    });
                            }
                        }
                    }
                    dependencies.insert(*root.as_bytes());
                }
            }
            if let Some(person) = delegated.or_else(|| fallback.reader()) {
                let auth = &peer?.verified;
                let direct = self.core.is_some_and(|core| {
                    core.role(actor).is_some_and(|r| r.can_read())
                        && auth.admits_space(&commonfabric_core_exec::roles::SpaceRoles::new(
                            core.store().members(),
                        ))
                        && auth.covers(&core.space_id())
                        && auth.cap().can_read()
                });
                let may_read = |shape: &FactoredLabel| {
                    let via_person = as_person.as_ref();
                    direct && clearance.allows(shape)
                        || via_person.is_some_and(|person| person.allows(shape))
                };
                let mut admitted = true;
                for value in classes.values() {
                    admitted &= may_read(labels.resolve(value).ok()?);
                }
                for reference in references.values() {
                    let label = reference.label(&did(&actor.0));
                    admitted &= label.is_some_and(|label| may_read(&label));
                }
                for label in restricted.values().flat_map(|readers| readers.labels()) {
                    admitted &= may_read(&label.clone().try_into().ok()?);
                }
                // An event does not run with a value that the session may not read.
                if !admitted && !skip {
                    return None;
                }
                // The clearance decides on each value for a grant that covers this
                // space. A grant for the home alone would open rows of this space
                // that the session may not read, so what it reads in the home is
                // withheld from a page that has such a row.
                if admitted || delegated.is_some() {
                    let members = SpaceRoles::new(self.store.members());
                    let space = self.application.space_id;
                    policy.access.granted = Some(auth.reading_as(person, space, &members));
                }
            }
            (None, world, origins, home_inputs)
        };
        if !mounted.sites.is_empty() {
            mounted.classes = classes;
        }
        Some(Projection {
            head,
            requests,
            page,
            mount_members,
            preview_rows,
            complete,
            historical,
            member_branch,
            provider_rows,
            provider_expiry,
            narrowed: loaded.is_some(),
            pins,
            handles,
            mounted,
            search: pending_search.map(|(query, site)| TextRead { query, site }),
            seeks,
            configured,
            origins,
            borrowed,
            external_fields,
            contextual,
            local,
            whole,
            policy,
            world,
            labels: std::mem::take(labels),
            classes: store,
            publication,
            session,
            home_inputs,
            dependencies: std::mem::take(&mut dependencies.read),
            omissions: Default::default(),
            positions,
        })
    }
}

/// Resolves the compiler's paired value and writable slots to the same
/// singleton column. The evaluator reads these through `World::inputs`.
pub(crate) fn bind_inputs(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    policy: &mut BrowserPolicy,
    bindings: &BTreeMap<InputId, Binding>,
    rows: &mut Vec<ConfirmedRow>,
    public: &commonfabric_core_kernel::TimedLabel,
) -> Option<()> {
    bind_resolved_inputs(
        plan,
        lock,
        policy,
        bindings,
        &inputs::References::new(),
        rows,
        public,
    )
}

/// Reserves the singleton slots whose values enter the world after decoding.
pub(crate) fn bind_resolved_inputs(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    policy: &mut BrowserPolicy,
    bindings: &BTreeMap<InputId, Binding>,
    references: &inputs::References,
    rows: &mut Vec<ConfirmedRow>,
    public: &commonfabric_core_kernel::TimedLabel,
) -> Option<()> {
    // Configured plans can expose parameter-only views without a source
    // lock. Leave their singleton inputs unresolved until a use needs them.
    if bindings.is_empty()
        && ((lock.is_none()
            && plan
                .rules
                .values()
                .any(|r| matches!(r.trigger, RuleTrigger::Demand { .. })))
            || !writes_inputs(plan))
    {
        return Some(());
    }
    let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
    bind_columns(plan, &lock, policy, bindings, references, rows, public)
}

/// Whether a handler of the plan can write one of its singleton inputs.
pub(crate) fn writes_inputs(plan: &ExecutablePlan) -> bool {
    plan.inputs.values().any(|i| {
        matches!(
            plan.types[i.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Writable { .. }
            }
        )
    })
}

pub(crate) fn bind_locked_inputs(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    policy: &mut BrowserPolicy,
    bindings: &BTreeMap<InputId, Binding>,
    rows: &mut Vec<ConfirmedRow>,
    public: &commonfabric_core_kernel::TimedLabel,
) -> Option<()> {
    bind_columns(
        plan,
        lock,
        policy,
        bindings,
        &inputs::References::new(),
        rows,
        public,
    )
}

/// The column each singleton input and each writable slot stands for, as the
/// lock names them. An unbound wish reads the designated root. A synthetic
/// singleton containing undefined would shadow that lookup.
pub(crate) fn input_columns(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    bindings: &BTreeMap<InputId, Binding>,
) -> Option<BTreeMap<InputId, FieldUse>> {
    let mut columns = BTreeMap::new();
    for (root, number, relation, def) in cursor::singletons(plan, lock) {
        for (name, &field) in &lock.fields.get(&number)?.active {
            let field = FieldId(field);
            def.fields.get(&field)?;
            let (input, state) = cursor::singleton_inputs(plan, lock, root, name, def, field)?;
            if let Some(writable) = state {
                columns.insert(writable, FieldUse { relation, field });
            }
            if plan.inputs.get(&input)?.wish.is_none() || bindings.contains_key(&input) {
                columns.insert(input, FieldUse { relation, field });
            }
        }
    }
    Some(columns)
}

/// Labels each required field without a value that has its value `elsewhere`,
/// as with a wish or a value for each person, and removes the label of the
/// others. The store takes a row without a required value only if it has a label
/// for it (STORE-23).
pub fn label_absent(
    def: &RelationDef,
    row: &mut commonfabric_core_store::binding::Row,
    elsewhere: impl Fn(FieldId) -> bool,
) {
    for (field, column) in &def.fields {
        if column.ty.optional || row.fields.contains_key(&field.0) {
            continue;
        }
        if elsewhere(*field) {
            // That the row has no value tells no more than the row.
            row.field_labels.insert(field.0, row.labels.existence);
        } else {
            row.field_labels.remove(&field.0);
        }
    }
}

/// The columns of the inputs that a wish supplies. [`input_columns`] leaves
/// them out.
pub fn wish_columns(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
) -> std::collections::BTreeSet<FieldUse> {
    let wishes = |id: &InputId| plan.inputs.get(id).is_some_and(|i| i.wish.is_some());
    let mut columns = std::collections::BTreeSet::new();
    let lock = lock
        .filter(|_| plan.inputs.keys().any(wishes))
        .and_then(|lock| PlanLock::parse(std::str::from_utf8(lock).ok()?).ok());
    let Some(lock) = lock else {
        return columns;
    };
    for (root, number, relation, def) in cursor::singletons(plan, &lock) {
        for (name, &field) in lock.fields.get(&number).iter().flat_map(|f| &f.active) {
            let field = FieldId(field);
            let input = cursor::singleton_inputs(plan, &lock, root, name, def, field);
            if input.is_some_and(|(input, _)| wishes(&input)) {
                columns.insert(FieldUse { relation, field });
            }
        }
    }
    columns
}

fn bind_columns(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    policy: &mut BrowserPolicy,
    bindings: &BTreeMap<InputId, Binding>,
    references: &inputs::References,
    rows: &mut Vec<ConfirmedRow>,
    public: &commonfabric_core_kernel::TimedLabel,
) -> Option<()> {
    policy.inputs.extend(input_columns(plan, lock, bindings)?);
    let mut resolved = 0;
    for (root, number, relation, def) in cursor::singletons(plan, lock) {
        let mut seed = commonfabric_core_store::image::Row::default();
        for (name, &field) in &lock.fields.get(&number)?.active {
            let field = FieldId(field);
            let column = def.fields.get(&field)?;
            let (input, _) = cursor::singleton_inputs(plan, lock, root, name, def, field)?;
            if let Some(binding) = bindings.get(&input) {
                if matches!(binding.source, Source::Reference(_)) && references.contains_key(&input)
                {
                    resolved += 1;
                    continue;
                }
                let (value, label) = crate::exec_core::bound_value(binding)?;
                seed.fields.insert(field.0, value);
                seed.field_labels.insert(field.0, label);
                resolved += 1;
            } else if column.storage == StorageClass::CollaborativeText && column.default.is_none()
            {
                seed.fields.insert(
                    field.0,
                    commonfabric_core_store::schema::Value::text(&Text::from("")),
                );
            } else if let Some(id) = column.default {
                let Constant::Value { value, .. } = &plan.constants[id.0 as usize] else {
                    return None;
                };
                let value = commonfabric_core_exec::eval::constant_datum(value, public);
                seed.fields.insert(
                    field.0,
                    client::encode_field(plan, column.ty.ty, &value).ok()?,
                );
            }
        }
        if let Some(existing) = rows.iter_mut().find(|r| r.relation == relation) {
            // The labeled absence of an optional value is a committed write
            // too. A required field has one if a wish or a link supplied its
            // value when the row was written. That field and a missing column
            // take their initial value and provenance from the seed.
            for (id, value) in seed.fields {
                let row = &mut existing.row;
                if row.fields.contains_key(&id)
                    || row.field_labels.contains_key(&id) && def.fields[&FieldId(id)].ty.optional
                {
                    continue;
                }
                row.fields.insert(id, value);
                match seed.field_labels.get(&id) {
                    Some(label) => row.field_labels.insert(id, *label),
                    None => row.field_labels.remove(&id),
                };
            }
        } else {
            seed.partition = if def.scope == Scope::PerSpace {
                0
            } else {
                policy.partition
            };
            seed.id = *client::session_key(policy.instance, relation, seed.partition)
                .id
                .as_bytes();
            rows.push(ConfirmedRow {
                relation,
                row: seed,
            });
        }
    }
    // A binding stays with the instance when a later plan removes its input.
    let bound = bindings.keys().filter(|id| plan.inputs.contains_key(id));
    (resolved == bound.count()).then_some(())
}

#[cfg(test)]
pub(super) fn test_directory(root: &std::path::Path) -> HostResult<(super::Directory, [u8; 32])> {
    use commonfabric_core_abi::space::Genesis;
    use commonfabric_core_exec::space_instance::PrincipalId;
    use commonfabric_core_identity::SigningKey;

    let directory = super::Directory::open(
        root,
        CreationPolicy {
            default: Some(1),
            ..Default::default()
        },
    )?;
    let key = SigningKey::from_seed(&[3; 32]);
    let id = key.did().digest();
    let mut genesis = Genesis {
        space_id: id,
        first_owner: id,
        root: None,
        created_at_ms: 0,
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(&key).unwrap();
    directory.create(PrincipalId(id), &genesis)?;
    Ok((directory, id))
}

#[tokio::test]
async fn queued_writers_cannot_starve_ingress_replenishment() -> HostResult<()> {
    let root = tempfile::tempdir()?;
    let (directory, id) = test_directory(root.path())?;
    let shared = &directory.shared;
    let mut first = shared.turn(id).await.unwrap();
    first.slot.wake(shared, id)?;
    let live = first.slot.live.as_mut().unwrap();
    let short = live.core.reserve_application(AdmissionConfig {
        block_size: 4.try_into()?,
        ..Default::default()
    })?;
    let bound = short.ingress_bound();
    live.application.admission = Some(short);
    assert!(live.application.needs_maintenance());

    let earlier = shared.turn(id);
    let maintenance = shared.maintenance_turn(id);
    let later = shared.turn(id);
    tokio::pin!(earlier, maintenance, later);
    assert!(futures_util::poll!(&mut earlier).is_pending());
    assert!(futures_util::poll!(&mut maintenance).is_pending());
    assert!(futures_util::poll!(&mut later).is_pending());
    drop(first);
    drop(earlier.await);
    let mut turn = maintenance.await.unwrap();
    assert!(futures_util::poll!(&mut later).is_pending());
    let live = turn.slot.live.as_mut().unwrap();
    live.application.maintain(&mut live.core)?;
    drop(turn);
    let next = later.await.unwrap();
    let live = next.slot.live.as_ref().unwrap();
    let block = live.application.admission.as_ref().unwrap();
    assert!(block.ingress_bound() > bound);
    assert_eq!(
        block.ingress_bound(),
        commonfabric_core_store::events::reserved_bound(live.core.store())?
    );
    assert!(!live.application.needs_maintenance());
    Ok(())
}

pub(crate) fn admission_config() -> AdmissionConfig {
    #[cfg(feature = "measure")]
    if let Some(&block_size) = super::measurement::INGRESS_BLOCK.get() {
        return AdmissionConfig {
            block_size,
            ..Default::default()
        };
    }
    AdmissionConfig::default()
}

fn reservations(store: &mut Store) -> HostResult<(AdmissionConfig, IngressReservations<'static>)> {
    // Administration and application turns share the durable ingress bound.
    // Each reserves above it, and the worker gives up what is left of its
    // block once another turn has reserved (`Worker::needs_ingress`).
    let config = admission_config();
    let (bound, append) = journal(store)?;
    let reservations = IngressReservations::open(store, config.block_size, bound, append)?;
    Ok((config, reservations))
}

fn admission(store: &mut Store) -> HostResult<ReadAdmission> {
    let (config, mut reservations) = reservations(store)?;
    let block = reservations.take_block(store)?;
    Ok(ReadAdmission::open(store, config, block)?)
}

#[cfg(test)]
#[test]
fn a_kept_position_is_the_first_free_one_after_the_list() {
    use commonfabric_core_ir::plan::LineageId;
    let list = |n| RelationKey {
        lineage: LineageId([1; 32]),
        relation: RelationId(n),
    };
    let row = |n: u8| (list(1), [n; 32]);
    let (ann, ben) = ((list(1), [1; 32]), (list(1), [2; 32]));
    // Rows with their new and their former places.
    type Rows<'a> = &'a [(u8, [u8; 32], Option<u64>)];
    let written = |rows: Rows, left: Rows| {
        let mut written = Written::default();
        for &(n, owner, at) in left {
            written.left.insert(row(n), (owner, at));
            written.rows.insert(row(n), RowWrite::Removed);
        }
        for &(n, owner, at) in rows {
            written.rows.insert(row(n), RowWrite::Placed((owner, at)));
        }
        written
    };
    let mut kept = Sequencing::default();
    let mut commit = |written: Written, extra: &[RowKey], appended: &[_]| {
        let changed: Vec<_> = written.rows.keys().chain(extra).copied().collect();
        kept.keep_positions(&changed, &written, appended);
        (
            kept.positions.get(&ann).copied(),
            kept.positions.get(&ben).copied(),
        )
    };
    // Two people append to lists of their own.
    let first = written(&[(1, ann.1, Some(6)), (2, ben.1, Some(3))], &[]);
    let both = [(ann, 7), (ben, 4)];
    assert_eq!(commit(first, &[], &both), (Some(7), Some(4)));
    // An edit leaves the position, and so does a removal before the last row.
    let edit = written(&[(1, ann.1, Some(6))], &[]);
    assert_eq!(commit(edit, &[], &[]), (Some(7), Some(4)));
    let middle = written(&[], &[(3, ann.1, Some(2))]);
    assert_eq!(commit(middle, &[], &[]), (Some(7), Some(4)));
    // A row that moves after the others takes the last place.
    let last = written(&[(3, ann.1, Some(9))], &[(3, ann.1, Some(2))]);
    assert_eq!(commit(last, &[], &[]), (Some(10), Some(4)));
    // Once the last row is removed or moves up, the list is read again.
    let up = written(&[(3, ann.1, Some(1))], &[(3, ann.1, Some(9))]);
    assert_eq!(commit(up, &[], &[]), (None, Some(4)));
    assert_eq!(
        commit(written(&[], &[(2, ben.1, Some(3))]), &[], &[]),
        (None, None)
    );
    let first = written(&[(1, ann.1, Some(6)), (2, ben.1, Some(3))], &[]);
    assert_eq!(commit(first, &[], &both), (Some(7), Some(4)));
    // A new row in the event that removes the last one is the last row then.
    let swap = written(&[(4, ben.1, Some(4))], &[(2, ben.1, Some(3))]);
    assert_eq!(commit(swap, &[], &[]), (Some(7), Some(5)));
    // A commit in another list changes neither.
    let other = [(list(2), [9; 32])];
    assert_eq!(commit(Written::default(), &other, &[]), (Some(7), Some(5)));
    // It is also read again after a row without a position, one whose former
    // place is not known, or one that the event did not write.
    let bare = written(&[(4, ben.1, None)], &[]);
    assert_eq!(commit(bare, &[], &[]), (Some(7), None));
    let placed = written(&[(4, ben.1, Some(4))], &[]);
    assert_eq!(commit(placed, &[], &[(ben, 5)]), (Some(7), Some(5)));
    let bare = written(&[(4, ben.1, None)], &[]);
    assert_eq!(commit(bare, &[], &[(ben, 6)]), (Some(7), None));
    // A first append cannot establish the position either. The other
    // owner's list in the same relation still has a known end.
    let mixed = written(&[(4, ben.1, None), (5, ben.1, Some(5))], &[]);
    assert_eq!(commit(mixed, &[], &[(ben, 6)]), (Some(7), None));
    let mut gone = Written::default();
    gone.rows.insert(row(1), RowWrite::Removed);
    assert_eq!(commit(gone, &[], &[(ann, 8)]), (None, None));
    let first = written(&[(1, ann.1, Some(6))], &[]);
    assert_eq!(commit(first, &[row(5)], &[(ann, 7)]), (None, None));
    // What an event would have appended counts only if it was stored.
    assert_eq!(commit(Written::default(), &[], &[(ann, 7)]), (None, None));
}

/// A page of the same space claims the store and gives its claim back. That
/// changes no row, so the positions stay. A batch of the page can change rows.
#[cfg(test)]
#[test]
fn a_kept_position_is_used_until_somebody_else_writes() {
    use commonfabric_core_ir::plan::LineageId;
    use commonfabric_core_store::{
        log::EventOutcome,
        sequencer::{BatchLimits, BatchOptions, OverlayView, QueuedEvent, Sequencer},
    };
    let list = RelationKey {
        lineage: LineageId([1; 32]),
        relation: RelationId(1),
    };
    let owner = [1; 32];
    let mut store = Store::open_in_memory().unwrap();
    let mut kept = Sequencing::default();
    let append = |kept: &mut Sequencing, store: &mut Store| {
        kept.claim(store, BatchLimits::default()).unwrap();
        let known = kept.positions.len();
        let mut written = Written::default();
        let row = (list, [7; 32]);
        written.rows.insert(row, RowWrite::Placed((owner, Some(4))));
        kept.keep_positions(&[row], &written, &[((list, owner), 5)]);
        known
    };
    assert_eq!(append(&mut kept, &mut store), 0);
    assert_eq!(kept.position(&store, list, owner), Some(5));
    for (ingress, writes) in [(1, false), (2, true)] {
        let mut page = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        if writes {
            let event = QueuedEvent {
                provenance: None,
                ingress,
                principal: owner,
                target: vec![],
                retry_key: None,
                plan_hash: [0; 32],
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 0,
                random_seed: [0; 32],
            };
            let mut handler = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
            };
            page.submit(vec![event], &mut handler, BatchOptions::default())
                .unwrap();
        }
        let expected = (!writes).then_some(5);
        assert_eq!(kept.position(&store, list, owner), expected);
        assert_eq!(append(&mut kept, &mut store), usize::from(!writes));
    }
    // A restored store can have the same batch number in another generation.
    kept.positions_at.0 += 1;
    assert_eq!(kept.position(&store, list, owner), None);
    assert_eq!(append(&mut kept, &mut store), 0);
}

#[cfg(test)]
#[test]
fn a_known_list_keeps_its_position_when_no_more_fit() {
    use commonfabric_core_ir::plan::LineageId;
    let relation = RelationKey {
        lineage: LineageId([1; 32]),
        relation: RelationId(1),
    };
    let owner = |n: usize| {
        let mut owner = [0; 32];
        owner[..8].copy_from_slice(&(n as u64).to_be_bytes());
        owner
    };
    let mut kept = Sequencing::default();
    let mut append = |n: usize, at: u64| {
        let mut written = Written::default();
        let row = (relation, [7; 32]);
        written
            .rows
            .insert(row, RowWrite::Placed((owner(n), Some(at))));
        kept.keep_positions(&[row], &written, &[((relation, owner(n)), at + 1)]);
        kept.positions.len()
    };
    for n in 0..Sequencing::POSITIONS {
        assert_eq!(append(n, 0), n + 1);
    }
    assert_eq!(append(0, 1), Sequencing::POSITIONS);
    assert_eq!(append(Sequencing::POSITIONS, 0), 1);
}

#[cfg(test)]
#[test]
fn repeated_reads_keep_verification_bound_to_the_installation() {
    use crate::exec_core::fixture::*;
    use std::sync::Arc;
    let mut store = Store::open_in_memory().unwrap();
    let worker = Worker::new(&mut store, &Default::default()).unwrap();
    let mut plan = fixture();
    let hash = executable_hash(&plan).unwrap();
    let bytes = encode_executable(&plan).unwrap();
    let installed = InstancePlan {
        plan: worker.plans.plan(&store, hash, &bytes).unwrap().unwrap(),
        hash,
        ui: None,
        branch: None,
        lock: None,
        existence: Default::default(),
    };
    let checked = installed.checked().unwrap();
    plan.views.clear();
    let replacement = encode_executable(&plan).unwrap();
    let verified = |hash| worker.plans.plan(&store, hash, &replacement).unwrap();
    assert!(verified(hash).is_none());
    let replaced = executable_hash(&plan).unwrap();
    assert!(verified(replaced).is_none());
    let again = worker.plans.plan(&store, hash, &bytes).unwrap().unwrap();
    assert!(Arc::ptr_eq(&installed.plan, &again));
    assert!(Arc::ptr_eq(&checked, &again));
}
