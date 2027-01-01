//! Evaluates a slow view that a request reads once without the turn of its
//! space, so that saves in the space go on meanwhile.
//!
//! Every read begins in the turn. If it takes longer than its [`Share`], it
//! starts again on a read-only copy of the space, which stays at one position
//! ([`SpaceCopy::evaluate`]). The answer waits for the turn again. There,
//! [`Evaluated::verdict`] decides whether the person may still see what the copy
//! showed. If a right has changed, nothing of the result is sent, and the view
//! is evaluated again.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use commonfabric_core_exec::space_instance::{Code, PrincipalId, Role};
use commonfabric_core_ir::{
    identity::Id,
    plan::{InputId, PlanHash},
};
use commonfabric_core_kernel::{Label, MemoPosition};
use commonfabric_core_store::{
    LabelClassId,
    binding::{self, Copied, Refused},
    instances::{Binding, Instance},
    labels::LabelStore,
    log::LaterRights,
    members::MemberEntry,
};
use tokio::sync::oneshot;

use super::{
    CreationPolicy, Left, Peer, SpaceId,
    application::{self, inputs},
    create::{Live, Shared},
    routing::Admission,
    views::Demand,
};
use crate::{
    HostResult,
    exec_core::cursor,
    http::socket::Request,
    protocol::{ClientMessage, Dictionaries, Positions, ReadOptions, SubscribeMessage},
};

/// How often a view starts again because a right changed while it was
/// evaluated. After that the client is asked to try later.
const RESTARTS: u8 = 3;

/// The time that a view may hold the turn of its space.
pub(super) struct Share {
    end: Instant,
    spent: AtomicBool,
}

impl Share {
    pub(super) fn new(share: Duration) -> Arc<Self> {
        Arc::new(Self {
            end: Instant::now() + share,
            spent: Default::default(),
        })
    }

    /// Runs `read`, and ends it with the first question after its time. Returns
    /// nothing if that happened, since the result can then have gaps.
    pub(super) fn during<T>(self: &Arc<Self>, read: impl FnOnce() -> T) -> Option<T> {
        let share = self.clone();
        let value = binding::read_unless(move || share.is_spent(), read);
        (!self.spent.load(Ordering::Relaxed)).then_some(value)
    }

    fn is_spent(&self) -> bool {
        if Instant::now() >= self.end {
            self.spent.store(true, Ordering::Relaxed);
        }
        self.spent.load(Ordering::Relaxed)
    }
}

/// Limits the copies of spaces that exist at the same time. Each one has several
/// database connections and the rows that its read has loaded, and occupies one
/// of the threads that serve all requests. A space has one place at most, and
/// the spaces that wait take turns.
pub(super) struct Places(Mutex<Occupied>);

struct Occupied {
    limit: usize,
    running: BTreeSet<SpaceId>,
    /// The requests that wait, by space. The space that is next comes first.
    waiting: VecDeque<(SpaceId, VecDeque<oneshot::Sender<Place>>)>,
    places: Weak<Places>,
}

/// The right to have a copy of one space.
pub(crate) struct Place {
    space: SpaceId,
    places: Option<Arc<Places>>,
}

impl Places {
    /// `threads` is how many threads serve requests. Half of them stay free.
    pub(super) fn new(threads: usize) -> Arc<Self> {
        Arc::new_cyclic(|places| {
            Self(Mutex::new(Occupied {
                limit: threads / 2,
                running: Default::default(),
                waiting: Default::default(),
                places: places.clone(),
            }))
        })
    }

    /// Whether a copy can run alongside a save.
    pub(super) fn enabled(&self) -> bool {
        self.0.lock().expect("copies").limit > 0
    }

    /// A place for `space` if one is free and nobody waits for it.
    pub(super) fn try_take(&self, space: SpaceId) -> Option<Place> {
        let mut occupied = self.0.lock().expect("copies");
        if !occupied.waiting.is_empty() {
            return None;
        }
        occupied.take(space)
    }

    /// Waits for a place. The request holds neither a thread nor a snapshot
    /// meanwhile. Dropping the result gives up its place in the queue.
    pub(super) async fn take(&self, space: SpaceId) -> Option<Place> {
        let wait = {
            let mut occupied = self.0.lock().expect("copies");
            if occupied.limit == 0 {
                return None;
            }
            let (send, wait) = oneshot::channel();
            match occupied.waiting.iter_mut().find(|(id, _)| *id == space) {
                Some((_, requests)) => requests.push_back(send),
                None => occupied.waiting.push_back((space, [send].into())),
            }
            occupied.hand_out();
            wait
        };
        wait.await.ok()
    }
}

impl Occupied {
    fn take(&mut self, space: SpaceId) -> Option<Place> {
        let places = self.places.upgrade()?;
        (self.running.len() < self.limit && self.running.insert(space)).then(|| Place {
            space,
            places: Some(places),
        })
    }

    /// Gives the free places to the spaces that wait. One that has more requests
    /// goes behind the others.
    fn hand_out(&mut self) {
        self.waiting.retain_mut(|(_, requests)| {
            requests.retain(|request| !request.is_closed());
            !requests.is_empty()
        });
        while self.running.len() < self.limit
            && let Some(next) = self
                .waiting
                .iter()
                .position(|(space, _)| !self.running.contains(space))
            && let Some((space, mut requests)) = self.waiting.remove(next)
        {
            let request = requests.pop_front();
            if !requests.is_empty() {
                self.waiting.push_back((space, requests));
            }
            if let Some((request, place)) = request.zip(self.take(space))
                && let Err(mut unused) = request.send(place)
            {
                // Its drop would wait for the lock that the caller holds.
                unused.places = None;
                self.running.remove(&space);
            }
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(places) = &self.places {
            let mut occupied = places.0.lock().expect("copies");
            occupied.running.remove(&self.space);
            occupied.hand_out();
        }
    }
}

/// What the evaluation of a view found, or nothing if the person may not read
/// it. The rows are missing if the view was refused.
pub(super) struct Found {
    pub demand: Option<(Demand, Option<Vec<u8>>)>,
    pub dictionaries: Dictionaries,
}

impl Found {
    /// Evaluates the view that `m` asks for on `live`, which is the space in its
    /// turn or a copy of it.
    pub(super) fn evaluate(
        live: &Live,
        peer: &Peer,
        m: &SubscribeMessage,
        options: &ReadOptions,
        branch: Option<u64>,
        presented: Option<commonfabric_core_exec::space_instance::Presentation>,
    ) -> Self {
        let mut dictionaries = super::routing::frame().dictionaries;
        let demand = Demand::new(live, peer, m, options, branch, presented).map(|mut demand| {
            let rows = demand.release(live, peer, m.sub_id, &mut dictionaries, false);
            (demand, rows)
        });
        Self {
            demand,
            dictionaries,
        }
    }

    fn application(&self) -> Option<&application::Subscription> {
        self.demand.as_ref()?.0.application.as_ref()
    }
}

/// How far a request that reads a view once has come.
#[derive(Default)]
enum Stage {
    /// The view is evaluated in the turn for as long as its [`Share`] lasts.
    #[default]
    Begin,
    /// The view needs a copy of the space, and has the place for it.
    Place(Place),
    /// The view was evaluated on a copy.
    Evaluated(Box<Evaluated>),
    /// The view is evaluated in the turn to its end.
    InTurn,
}

/// A request that can leave the turn of its space.
#[derive(Default)]
pub(crate) struct Outside {
    stage: Stage,
    restarts: u8,
    next: Handoff,
}

/// Where a turn leaves what its request has to do outside it.
#[derive(Clone, Default)]
pub(crate) struct Handoff(Arc<Mutex<Option<Next>>>);

impl Handoff {
    /// Only a request that still has authority can leave work for another turn.
    pub(super) fn send(self, next: Next) {
        *self.0.lock().expect("next step") = Some(next);
    }

    pub(crate) fn take(&self) -> Option<Next> {
        self.0.lock().expect("next step").take()
    }
}

/// The next step of a request that has left the turn. It has no answer yet.
pub(crate) struct Next {
    space: SpaceId,
    message: SubscribeMessage,
    options: ReadOptions,
    restarts: u8,
    left: Option<Left>,
    work: Work,
}

enum Work {
    /// Waits for a place among the copies.
    Wait,
    Evaluate(Box<SpaceCopy>),
}

/// What one turn did for a request that reads a view once.
pub(super) enum Step {
    /// A view evaluated in this turn.
    Answer(Box<Found>),
    /// A view evaluated on a copy and checked against this turn.
    Copied(Box<Found>),
    /// The request goes on outside the turn.
    Outside(Handoff, Box<Next>),
    /// Nobody waits for the answer any more.
    Left,
    /// A right changed each time that the view was evaluated.
    Busy,
}

impl Outside {
    pub(crate) fn new(next: Handoff) -> Self {
        Self {
            next,
            ..Default::default()
        }
    }

    /// Does what the request needs of the turn that the caller holds.
    pub(super) fn step(
        mut self,
        live: &Live,
        policy: &CreationPolicy,
        peer: &Peer,
        (m, options): (&SubscribeMessage, &ReadOptions),
        left: Option<&Left>,
    ) -> Step {
        let evaluate = || Found::evaluate(live, peer, m, options, None, None);
        let mut place = None;
        if !matches!(self.stage, Stage::Begin) {
            // The copy can have kept the log from being copied, and no commit may
            // follow that would do it.
            let store = live.core.store();
            if store.log_is_full().unwrap_or_default() {
                // The next commit reports an error of the log.
                let _ = store.copy_log(|_| {});
            }
        }
        match std::mem::take(&mut self.stage) {
            Stage::Begin => {
                // A share of zero can end the read before its first statement.
                // Check whether the session still waits before taking a place.
                if binding::is_unwanted() {
                    return Step::Left;
                }
                let share = Share::new(policy.view_share());
                let found = share.during(evaluate);
                if left.is_some_and(Left::is_set) {
                    return Step::Left;
                }
                if let Some(found) = found {
                    return Step::Answer(Box::new(found));
                }
                // The evaluation ended somewhere in the middle.
                live.notes.forget_reads();
            }
            Stage::Place(taken) => place = Some(taken),
            Stage::Evaluated(mut evaluated) => {
                let verdict = evaluated.verdict(live, peer, m);
                if verdict == Verdict::Holds {
                    evaluated.compare(live, peer, m, options);
                    return Step::Copied(Box::new(evaluated.found));
                }
                if self.restarts == RESTARTS {
                    if verdict == Verdict::Late {
                        // The evaluation can take longer than what it shows is
                        // right, for example the current second.
                        again_in_turn("a time limit passed during each evaluation");
                        return Self::to_the_end(left, evaluate);
                    }
                    return Step::Busy;
                }
                self.restarts += 1;
            }
            Stage::InTurn => return Self::to_the_end(left, evaluate),
        }
        let space = live.core.space_id();
        let place = place.or_else(|| {
            let directory = live.application.directory.upgrade()?;
            directory.places.try_take(space)
        });
        let work = match place.map(|place| SpaceCopy::new(live, place)) {
            None => Work::Wait,
            Some(Ok(copy)) => Work::Evaluate(Box::new(copy)),
            Some(Err(error)) => {
                again_in_turn(&format!("the space could not be copied: {error}"));
                return Self::to_the_end(left, evaluate);
            }
        };
        Step::Outside(
            self.next,
            Box::new(Next {
                space,
                message: m.clone(),
                options: options.clone(),
                restarts: self.restarts,
                left: left.cloned(),
                work,
            }),
        )
    }

    /// Evaluates the view in the turn, however long that takes.
    pub(super) fn to_the_end(left: Option<&Left>, evaluate: impl FnOnce() -> Found) -> Step {
        let found = evaluate();
        if left.is_some_and(Left::is_set) {
            return Step::Left;
        }
        Step::Answer(Box::new(found))
    }
}

impl Next {
    /// Waits for the place that the request needs, if it has none.
    pub(crate) async fn wait(&mut self, directory: &Shared) -> Option<Resumed> {
        match self.work {
            Work::Evaluate(_) => None,
            Work::Wait => {
                let place = directory.places.take(self.space).await;
                let stage = place.map_or(Stage::InTurn, Stage::Place);
                Some(self.resume(stage))
            }
        }
    }

    /// Evaluates the view on the copy of its space. Returns nothing if nobody
    /// waits for it any more.
    pub(crate) fn evaluate(mut self, directory: &Shared, peer: &Peer) -> Option<Resumed> {
        let Work::Evaluate(copy) = std::mem::replace(&mut self.work, Work::Wait) else {
            return Some(self.resume(Stage::InTurn));
        };
        let left = self.left.clone();
        let start = Instant::now();
        let evaluated = copy.evaluate(peer, &self.message, &self.options, left.as_ref());
        // The turns on either side count only the live space's connections.
        // Each attempt does work even if its answer cannot be delivered.
        super::work::record("subscribe", start.elapsed(), &copy.live);
        drop(copy);
        if left.as_ref().is_some_and(Left::is_set) {
            return None;
        }
        let stage = match evaluated {
            Ok(mut evaluated) => {
                evaluated.follow(directory, self.space);
                Stage::Evaluated(Box::new(evaluated))
            }
            Err(cause) => {
                again_in_turn(&cause);
                Stage::InTurn
            }
        };
        Some(self.resume(stage))
    }

    fn resume(&self, stage: Stage) -> Resumed {
        Resumed {
            stage,
            request: Request::View(
                ClientMessage::Subscribe(self.message.clone()),
                self.options.clone(),
            ),
            restarts: self.restarts,
            left: self.left.clone(),
        }
    }
}

/// A request that comes back for the turn of its space.
pub(crate) struct Resumed {
    pub(crate) request: Request,
    stage: Stage,
    restarts: u8,
    left: Option<Left>,
}

impl Resumed {
    pub(crate) fn admission(self, next: Handoff) -> (Request, Admission) {
        let outside = Outside {
            stage: self.stage,
            restarts: self.restarts,
            next,
        };
        (self.request, Admission::resumed(self.left, outside))
    }
}

/// Counts the views that had to be evaluated in the turn after all, and tells
/// the operator of the first, the second, the fourth and so on.
fn again_in_turn(cause: &str) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if count.is_power_of_two() {
        let what = format!("A slow view held up its space (number {count} since the start)");
        crate::auth::log_error(&what, cause);
    }
}

/// One space at one position, for the evaluation of one view.
pub(super) struct SpaceCopy {
    live: Live,
    copied: Copied,
    /// Given back when the connections of the copy have closed.
    _place: Option<Place>,
}

impl SpaceCopy {
    /// Copies `live`. The caller holds its turn.
    fn new(live: &Live, place: Place) -> HostResult<Self> {
        let mut copy = Self::at(live, crate::lifecycle::now() / 1000)?;
        copy._place = Some(place);
        Ok(copy)
    }

    fn at(live: &Live, time: u64) -> HostResult<Self> {
        // One for the reader of the space, and one for each thread that loads.
        let (live, copied) = live.reading_copy(time, 1 + crate::exec_core::loaders())?;
        Ok(Self {
            live,
            copied,
            _place: None,
        })
    }

    /// Evaluates the view. The error says why the result cannot be used.
    fn evaluate(
        &self,
        peer: &Peer,
        m: &SubscribeMessage,
        options: &ReadOptions,
        left: Option<&Left>,
    ) -> Result<Evaluated, String> {
        let live = &self.live;
        let evaluated = self.copied.during(|| {
            Left::during(left, || {
                let found = Found::evaluate(live, peer, m, options, None, None);
                let rights = Rights::of(live, peer, m, &found);
                (found, rights)
            })
        });
        match self.copied.refused() {
            Some(Refused::Write(what)) => {
                let message = format!("the evaluation of a view tried to write: {what}");
                // In a test the change that made it write has to be found.
                assert!(!cfg!(test) && !cursor::check_loads(), "{message}");
                return Err(message);
            }
            Some(Refused::Missing(what)) => return Err(format!("the view needs {what}")),
            None => {}
        }
        let (found, rights) = evaluated.map_err(|error| error.to_string())?;
        let rights = rights.ok_or("the rights of the reader could not be read")?;
        let positions = self.copied.positions();
        Ok(Evaluated {
            found,
            rights,
            time: self.copied.time(),
            batch: positions.batch,
            generation: positions.generation,
            restores: (live.generation, live.journal_gap_gen),
            later: Some(LaterRights::new(positions.batch)),
        })
    }
}

/// A view as it was at the position of a copy.
struct Evaluated {
    found: Found,
    rights: Rights,
    time: u64,
    batch: u64,
    generation: u64,
    restores: (u64, u64),
    /// What the commits since then did. Nothing if that is not known.
    later: Option<LaterRights>,
}

/// All that decides whether a person may have a view besides the labels of its
/// rows. Two of them are equal if nothing of it has changed.
struct Rights {
    installed: Option<(PlanHash, Option<Vec<u8>>, Label)>,
    /// The role under which the session reads, the one that it has itself and
    /// the person it reads for.
    access: (Option<Role>, Option<Role>, Option<PrincipalId>),
    members: Option<Vec<MemberEntry>>,
    policies: MemoPosition,
    code: Code,
    /// The instance and those that it reads.
    instances: BTreeMap<SpaceId, Installed>,
    /// Lists of people read by the policies of the instance and its providers.
    roles: BTreeMap<SpaceId, inputs::Roles>,
}

/// What the space says about one instance.
#[derive(Eq, PartialEq)]
struct Installed {
    row: Option<Instance>,
    label: Option<LabelClassId>,
    bindings: BTreeMap<InputId, Binding>,
}

impl Rights {
    fn of(live: &Live, peer: &Peer, m: &SubscribeMessage, found: &Found) -> Option<Self> {
        let instance = m.instance.as_slice().try_into().ok()?;
        let installed = live.instance_plan(peer, instance, None);
        let read = found.application().into_iter();
        let read = read.flat_map(|read| read.dependencies.iter().copied());
        let instances = installed_at(live, read.chain([instance]))?;
        let roles = roles_at(live, peer, &instances)?;
        Some(Self {
            installed: installed.map(|found| (found.hash, found.lock, found.existence)),
            access: access(live, peer),
            members: live.core.store().members().snapshot(),
            policies: LabelStore::open(live.core.store()).ok()?.position(),
            code: live.core.code(),
            instances,
            roles,
        })
    }

    /// Whether the members, the policies, the plans and the instances are those
    /// of `live`. Only a commit that administers the space changes them.
    fn are_those_of(&self, live: &Live) -> bool {
        let store = live.core.store();
        let policies = LabelStore::open(store).map(|labels| labels.position());
        self.members.is_some()
            && self.members == store.members().snapshot()
            && policies.is_ok_and(|policies| policies == self.policies)
            && live.core.code() == self.code
            && installed_at(live, self.instances.keys().copied())
                .is_some_and(|instances| instances == self.instances)
    }
}

/// Resolves the same stored rosters as a projection. A save to another field
/// of a roster's instance leaves the decision unchanged.
fn roles_at(
    live: &Live,
    peer: &Peer,
    instances: &BTreeMap<SpaceId, Installed>,
) -> Option<BTreeMap<SpaceId, inputs::Roles>> {
    let mut roles = BTreeMap::new();
    for (&id, instance) in instances {
        instance.row.as_ref()?;
        let plan = live.instance_plan(peer, id, None)?;
        if !inputs::uses_roles(&plan.plan) {
            continue;
        }
        let mut labels = LabelStore::open(live.core.store()).ok()?;
        let people = live
            .reader
            .borrow_mut()
            .read(|snapshot| {
                application::stored_roles(
                    snapshot,
                    &live.application.plans,
                    &plan,
                    Id::from_bytes(id),
                    &mut labels,
                    |_| {},
                )
            })
            .ok()?;
        roles.insert(id, people);
    }
    Some(roles)
}

fn access(live: &Live, peer: &Peer) -> (Option<Role>, Option<Role>, Option<PrincipalId>) {
    (
        peer.read_access(live),
        peer.direct_read(live),
        peer.reader(live),
    )
}

fn installed_at(
    live: &Live,
    ids: impl Iterator<Item = SpaceId>,
) -> Option<BTreeMap<SpaceId, Installed>> {
    let ids: BTreeSet<_> = ids.collect();
    let read = live.reader.borrow_mut().read(|snapshot| {
        ids.into_iter()
            .map(|bytes| {
                let id = Id::from_bytes(bytes);
                let installed = Installed {
                    row: snapshot.instance(id)?,
                    label: snapshot.instance_label(id)?,
                    bindings: snapshot.bindings(id)?,
                };
                Ok((bytes, installed))
            })
            .collect()
    });
    read.ok()
}

/// Whether the result of a copy can be sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    /// Whatever the person could read when the copy was made they can read now.
    Holds,
    /// A right changed.
    Changed,
    /// No right changed, but what the view shows has expired.
    Late,
}

impl Evaluated {
    /// Reads what commits did to the rights of the result, so that the turn has
    /// little of it left to read. What this finds is never a yes: the turn does
    /// all of [`Self::verdict`].
    fn follow(&mut self, directory: &Shared, space: SpaceId) {
        let Some(readers) = directory.readers(space) else {
            return;
        };
        if let Some(lane) = readers.lock().expect("space readers").as_mut() {
            self.read_later(&mut lane.reader);
        }
    }

    fn read_later(&mut self, reader: &mut binding::Reader) {
        let generation = self.generation;
        let Some(later) = &mut self.later else {
            return;
        };
        let read = reader.read(|snapshot| later.extend(snapshot, generation));
        if !read.unwrap_or(false) {
            self.later = None;
        }
    }

    /// Whether the person may have the result now. The caller holds the turn, so
    /// that no commit comes between this and the answer.
    fn verdict(&mut self, live: &Live, peer: &Peer, m: &SubscribeMessage) -> Verdict {
        let now = crate::lifecycle::now();
        if !self.may_read(live, peer, m, now) {
            return Verdict::Changed;
        }
        let read = self.found.application();
        if read.is_some_and(|read| read.expiry.passed((now / 1000) as i64)) {
            return Verdict::Late;
        }
        Verdict::Holds
    }

    fn may_read(&mut self, live: &Live, peer: &Peer, m: &SubscribeMessage, now: u64) -> bool {
        if self.restores != (live.generation, live.journal_gap_gen)
            || !peer.active()
            || peer.verified.live(now).is_err()
            || access(live, peer) != self.rights.access
        {
            return false;
        }
        let installed = m
            .instance
            .as_slice()
            .try_into()
            .ok()
            .and_then(|instance| live.instance_plan(peer, instance, None))
            .map(|found| (found.hash, found.lock, found.existence));
        if installed != self.rights.installed {
            return false;
        }
        self.read_later(&mut live.reader.borrow_mut());
        let Some(later) = &self.later else {
            return false;
        };
        if later.moved || later.administered && !self.rights.are_those_of(live) {
            return false;
        }
        // The roster can be stored by the instance itself or by a provider.
        if !self.rights.roles.is_empty()
            && self
                .rights
                .instances
                .keys()
                .any(|id| later.owners.contains(id))
            && roles_at(live, peer, &self.rights.instances)
                .is_none_or(|roles| roles != self.rights.roles)
        {
            return false;
        }
        later.classes.is_empty() || allows(live, peer, now / 1000, &later.classes)
    }

    /// In tests, checks the copy against the space itself: if nothing was
    /// committed since the copy was made, both show the same.
    fn compare(&self, live: &Live, peer: &Peer, m: &SubscribeMessage, options: &ReadOptions) {
        if !cursor::check_loads() {
            return;
        }
        let head = live.reader.borrow_mut().read(|s| s.image_positions());
        if head.is_ok_and(|head| (head.generation, head.batch) == (self.generation, self.batch)) {
            let whole = Found::evaluate(live, peer, m, options, None, None);
            same(&self.found, &whole, self.time);
        }
    }
}

/// Whether the reader may see values with these labels, whatever a policy could
/// release to them besides.
fn allows(live: &Live, peer: &Peer, time: u64, classes: &BTreeSet<LabelClassId>) -> bool {
    let Ok(store) = LabelStore::open(live.core.store()) else {
        return false;
    };
    let clearance = crate::describe::clearance_at(
        peer.session.principal,
        &store,
        time,
        peer.limit(live).as_ref(),
    )
    .for_labeled_delivery();
    let grant = peer.reader(live).map(|person| {
        let members = commonfabric_core_exec::roles::SpaceRoles::new(live.core.store().members());
        let grant = peer
            .verified
            .reading_as(person, live.core.space_id(), &members);
        crate::describe::clearance_at(person, &store, time, grant.limit.as_ref())
            .for_labeled_delivery()
    });
    let viewer = cursor::Viewer {
        store: &store,
        clearance: &clearance,
        has_read_grant: peer.verified.has_read_grant(),
        grant: grant.as_ref(),
    };
    classes.iter().all(|&class| viewer.allows(class))
}

/// Under `CF_CHECK_LOADS`, evaluates a view that was read in the turn on a copy
/// too. This finds an evaluation that reads something which the copy lacks.
pub(super) fn check_copy(
    live: &Live,
    peer: &Peer,
    m: &SubscribeMessage,
    options: &ReadOptions,
    found: &Found,
    time: u64,
) {
    if crate::lifecycle::now() / 1000 != time {
        return;
    }
    // A store in memory cannot be copied.
    let Ok(copy) = SpaceCopy::at(live, time) else {
        return;
    };
    if let Ok(evaluated) = copy.evaluate(peer, m, options, None) {
        same(&evaluated.found, found, time);
    }
}

/// Compares two evaluations of one view. A clock that has gone on can change
/// what a view shows, so that this needs both within the second `time`.
fn same(copy: &Found, space: &Found, time: u64) {
    type Shown<'a> = (Option<&'a [u8]>, Option<Positions>, &'a Dictionaries);
    fn shown(found: &Found) -> Shown<'_> {
        let read = found.demand.as_ref();
        (
            read.and_then(|(_, rows)| rows.as_deref()),
            read.and_then(|(demand, _)| Some(demand.application.as_ref()?.positions)),
            &found.dictionaries,
        )
    }
    // An interrupted evaluation can be missing rows.
    if !binding::is_unwanted() && crate::lifecycle::now() / 1000 == time {
        assert!(
            shown(copy) == shown(space),
            "A copy of the space shows something else"
        );
    }
}

#[cfg(test)]
mod tests;
