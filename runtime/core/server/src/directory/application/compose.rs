//! Resolves instance edges at the authenticated reader's position. Every
//! provider runs with the caller's session and its own policies and inputs.

use super::*;
use crate::{
    exec_core::composition::{
        Declaration, Exported, Frame, MemberSelection, RowOrigin, SpaceAccess, Unreadable,
        remove_windows, transfer_export,
    },
    http::PlanAssets,
};
use commonfabric_core_exec::{Reference, Value};

use crate::directory::{
    remote::{ExportImage, ImageKey, RemoteLookup, SourceCut},
    wave::MAX_DERIVATION_HOPS,
};
use crate::exec_core::{
    Handles, PublishedSpaceHead, columns::flag_key, readable_field, wished_handles,
};
#[cfg(test)]
use commonfabric_core_kernel::Recipient;
use commonfabric_core_kernel::{Label, LedBy, ReadLimit};
use std::sync::Weak;

type Space = [u8; 32];

/// A publication often follows the same handles that acquired the leases.
/// Use their addresses together only when one version check covers them all.
fn leased_addresses(
    store: &Store,
    leases: &BTreeMap<crate::exec_core::Target, Lease>,
    ids: &[Id],
) -> Option<BTreeMap<Id, commonfabric_core_store::instances::ExternalInstance>> {
    use crate::exec_core::Target;
    use commonfabric_core_store::instances::ExternalInstance;
    if ids.len() < 2 || ids.len() > leases.len() {
        return None;
    }
    let mut version = None;
    let mut found = BTreeMap::new();
    for &id in ids {
        let lease = leases.get(&Target::Handle(*id.as_bytes()))?;
        let (instance, at) = lease.address?;
        if *version.get_or_insert(at) != at {
            return None;
        }
        found.insert(
            id,
            ExternalInstance {
                space: lease.space,
                instance,
            },
        );
    }
    (Lease::version(store)? == version?).then_some(found)
}

#[test]
fn leased_addresses_survive_a_row_commit_but_not_a_change_by_another_writer() -> HostResult<()> {
    use crate::exec_core::Target;
    use commonfabric_core_store::instances::ExternalInstance;
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("space.sqlite"))?;
    store.prepare_instances()?;
    let targets = [2, 3].map(|n| ExternalInstance {
        space: [n; 32],
        instance: Id::from_bytes([1; 32]),
    });
    store.write(|w| {
        for at in targets {
            w.bind_external_instance(at)?;
        }
        Ok(())
    })?;
    let ids = targets.map(|at| at.handle());
    let version = Lease::version(&store).unwrap();
    let leases = targets
        .into_iter()
        .map(|at| {
            (
                Target::Handle(*at.handle().as_bytes()),
                Lease {
                    space: at.space,
                    address: Some((at.instance, version)),
                },
            )
        })
        .collect();
    store.write(|w| {
        w.bind_external_instance(ExternalInstance {
            space: [4; 32],
            ..targets[0]
        })
    })?;
    let expected = store.read(|s| s.external_instances(&ids))?;
    assert_eq!(leased_addresses(&store, &leases, &ids), Some(expected));
    let mut partial = ids;
    partial[1] = Id::from_bytes([4; 32]);
    assert!(leased_addresses(&store, &leases, &partial).is_none());
    let mut mixed = leases.clone();
    let second = mixed.get_mut(&Target::Handle(*ids[1].as_bytes())).unwrap();
    second.address = Some((targets[1].instance, (version.0, version.1 + 1)));
    assert!(leased_addresses(&store, &mixed, &ids).is_none());
    let other = rusqlite::Connection::open(store.path())?;
    other.execute("DELETE FROM external_instances", [])?;
    assert!(leased_addresses(&store, &leases, &ids).is_none());
    assert!(store.read(|s| s.external_instances(&ids))?.is_empty());
    Ok(())
}

/// What sessions read from instances of other spaces, by the session, the
/// handle of the instance, and the plan and interface it was read for.
pub(in crate::directory) type ForeignReads =
    BTreeMap<([u8; 32], Id, PlanHash, InterfaceId), Foreign>;

/// A provider that could be read itself, but not the spaces behind it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::directory) struct Blocked {
    /// Every space the provider asked for, also through another one.
    pub asked: std::collections::BTreeSet<Space>,
    /// The spaces that could not be read.
    pub obstacles: std::collections::BTreeSet<Space>,
}

/// The spaces that the reads of a turn, or of one view in it, asked for.
#[derive(Default)]
pub(in crate::directory) struct Attempt {
    pub asked: std::collections::BTreeSet<Space>,
    /// The spaces that could not be read, and the blocked providers.
    pub busy: std::collections::BTreeSet<Space>,
    pub blocked: BTreeMap<Space, Blocked>,
}

impl Attempt {
    /// Exchanges this with what `notes` currently records.
    pub fn swap(&mut self, notes: &ReadNotes) {
        std::mem::swap(&mut self.asked, &mut notes.remote_dependencies.borrow_mut());
        std::mem::swap(&mut self.busy, &mut notes.busy_sources.borrow_mut());
        std::mem::swap(&mut self.blocked, &mut notes.blocked.borrow_mut());
    }

    /// Every space asked for, also by a blocked provider.
    pub fn all(&self) -> impl Iterator<Item = Space> + '_ {
        let behind = self.blocked.values().flat_map(|b| &b.asked);
        self.asked.iter().chain(behind).copied()
    }

    /// The spaces that could not be read, also behind a provider.
    pub fn obstacles(&self) -> impl Iterator<Item = Space> + '_ {
        let own = self
            .busy
            .iter()
            .filter(|space| !self.blocked.contains_key(*space));
        let behind = self.blocked.values().flat_map(|b| &b.obstacles);
        own.chain(behind).copied()
    }

    /// Adds what `provider` asked for while `reader` read it. Returns whether
    /// an obstacle blocked the provider. The obstacles are busy for the reader
    /// too, because whether an event can wait depends on them.
    fn add(&mut self, reader: Space, provider: Space, read: &Attempt) -> bool {
        if read.busy.is_empty() {
            return false;
        }
        let found = self.busy.contains(&provider) && !self.blocked.contains_key(&provider);
        let blocked = self.blocked.entry(provider).or_default();
        // An earlier read could not use the provider itself.
        if found {
            blocked.obstacles.insert(provider);
        }
        blocked.asked.extend(read.all().filter(|&s| s != reader));
        blocked
            .obstacles
            .extend(read.obstacles().filter(|&s| s != reader));
        self.busy.insert(provider);
        self.busy.extend(&self.blocked[&provider].obstacles);
        true
    }

    /// Adds what another view of the same turn recorded.
    fn merge(&mut self, mut other: Attempt) {
        // One view could not use a provider itself, and the other found it
        // blocked by a space behind it.
        for space in &other.busy {
            if !other.blocked.contains_key(space)
                && let Some(blocked) = self.blocked.get_mut(space)
            {
                blocked.obstacles.insert(*space);
            }
        }
        for (provider, read) in other.blocked {
            let unread = self.busy.contains(&provider) && !self.blocked.contains_key(&provider);
            let blocked = self.blocked.entry(provider).or_default();
            if unread {
                blocked.obstacles.insert(provider);
            }
            blocked.asked.extend(read.asked);
            blocked.obstacles.extend(read.obstacles);
        }
        self.asked.append(&mut other.asked);
        self.busy.extend(other.busy);
    }
}

/// Keeps the obstacles that one view meets apart from those of the views before
/// it in the same turn. A provider can be blocked for one viewer alone, for
/// example by the space of the viewer's profile.
pub(super) struct ViewRead<'a> {
    notes: &'a ReadNotes,
    earlier: Attempt,
}

impl<'a> ViewRead<'a> {
    pub fn new(notes: &'a ReadNotes) -> Self {
        let mut earlier = Attempt::default();
        earlier.swap(notes);
        // A view can use what an earlier one has read, and depends on it too.
        notes
            .remote_dependencies
            .replace(std::mem::take(&mut earlier.asked));
        Self { notes, earlier }
    }
}

impl Drop for ViewRead<'_> {
    fn drop(&mut self) {
        let mut turn = std::mem::take(&mut self.earlier);
        let mut read = Attempt::default();
        read.swap(self.notes);
        turn.merge(read);
        turn.swap(self.notes);
    }
}

// A nested read can use the remaining reservations. It also learns which
// spaces its callers hold, because it can never acquire their turns.
struct SourceLoan<'a> {
    consumer: &'a ReadNotes,
    provider: &'a ReadNotes,
    held: Vec<Space>,
    /// The remote spaces the consumer refers to by other edges.
    touched: std::collections::BTreeSet<Space>,
    /// What the provider's own reads asked for.
    attempt: Attempt,
}

impl<'a> SourceLoan<'a> {
    fn new(consumer: &'a ReadNotes, space: Space, provider: &'a ReadNotes) -> Self {
        consumer.sources.swap(&provider.sources);
        consumer.checked_sources.swap(&provider.checked_sources);
        let touched = std::mem::take(&mut consumer.remote.borrow_mut().touched);
        consumer.remote.swap(&provider.remote);
        let mut held = consumer.held.borrow().clone();
        held.push(space);
        let mut attempt = Attempt::default();
        attempt.swap(provider);
        Self {
            consumer,
            provider,
            held: provider.held.replace(held),
            touched,
            attempt,
        }
    }

    /// Takes what the provider has asked for.
    fn attempt(&self) -> Attempt {
        let mut attempt = Attempt::default();
        attempt.swap(self.provider);
        attempt
    }

    /// Returns the remote spaces the provider has referred to.
    fn touched(&self) -> std::collections::BTreeSet<Space> {
        self.provider.remote.borrow().touched.clone()
    }
}

impl Drop for SourceLoan<'_> {
    fn drop(&mut self) {
        self.consumer.sources.swap(&self.provider.sources);
        self.consumer
            .checked_sources
            .swap(&self.provider.checked_sources);
        self.consumer.remote.swap(&self.provider.remote);
        self.consumer
            .remote
            .borrow_mut()
            .touched
            .append(&mut self.touched);
        self.provider.held.replace(std::mem::take(&mut self.held));
        self.attempt.swap(self.provider);
    }
}

/// The receipt keeps the observed position even after the writer retires
/// its head. The watcher needs only the identity of that cut.
#[derive(Clone)]
pub(in crate::directory) struct Observation {
    pub cut: SourceCut,
    pub basis: commonfabric_core_store::log::RemoteBasisEntry,
}

impl Worker {
    /// Tells the operator, once, that an instance fails for those that refer to
    /// it. They show it as unavailable, which does not say why.
    fn unreadable(&self, id: Id, plan: PlanHash, reason: impl std::fmt::Display) {
        let what = "The instances that refer to it cannot read it";
        self.report_once(id, plan, what, reason);
    }

    /// Tells the operator what fails in an instance, once for as long as the
    /// space is open.
    pub(super) fn report_once(
        &self,
        id: Id,
        plan: PlanHash,
        what: &'static str,
        reason: impl std::fmt::Display,
    ) {
        // Nothing is wrong with an instance whose reader has left.
        if !binding::is_unwanted() && self.unreadable.borrow_mut().insert((id, plan, what)) {
            let [id, plan] = [id.as_bytes(), &plan.0].map(|bytes| crate::auth::hex(bytes));
            let instance = format!("Instance {id} with plan {plan}");
            crate::auth::log_error(&instance, format!("{what}: {reason}"));
        }
    }
}

impl ReadNotes {
    /// XSPACE-59. An edge back into a space on the current path is unavailable
    /// at once. Its turn is held by a caller of this read, so waiting for it
    /// would never end. [`Trail`] limits how long the path is.
    fn follows(&self, space: Space) -> bool {
        let follows = !self.held.borrow().contains(&space);
        if !follows {
            self.cuts.borrow_mut().insert(space);
        }
        follows
    }

    /// Takes over the edges a provider's read could not follow. An edge back
    /// into `space`, the space of these notes, is cut on every path that reads
    /// the provider from here. Returns whether another cut depends on the
    /// path, so that the result cannot answer a different one.
    fn absorb_cuts(&self, space: Space, mut cuts: std::collections::BTreeSet<Space>) -> bool {
        cuts.remove(&space);
        let depends = !cuts.is_empty();
        self.cuts.borrow_mut().append(&mut cuts);
        depends
    }

    // A diamond can reach the same space through two different providers.
    // Keep the first cut and retry through the edge the consumer watches.
    fn record_observation(
        &self,
        directory: &super::Reach,
        provider: Space,
        observation: Observation,
    ) -> Option<()> {
        use std::collections::btree_map::Entry;
        match self.observed.borrow_mut().entry(observation.basis.space_id) {
            Entry::Vacant(entry) => {
                entry.insert(observation);
            }
            Entry::Occupied(entry) => {
                let first = entry.get();
                if first.basis != observation.basis || !first.cut.same(&observation.cut) {
                    if first.basis == observation.basis
                        && let Some(check) = self.checked_sources.borrow_mut().as_mut()
                    {
                        check.republished = true;
                    }
                    self.disagree(directory, provider, [&first.cut, &observation.cut]);
                    return None;
                }
            }
        }
        Some(())
    }
}

/// Lets a render read remote values until it drops.
pub(super) struct Display<'a>(&'a ReadNotes);

impl Drop for Display<'_> {
    fn drop(&mut self) {
        self.0.remote.borrow_mut().display = false;
    }
}

impl ReadNotes {
    /// Forgets the reads of a request that is answered `busy`. The turn would
    /// otherwise refresh the open views for them. A client repeats the request,
    /// and it would find its source in use by that refresh each time.
    pub(in crate::directory) fn forget_reads(&self) {
        Attempt::default().swap(self);
        self.observed.take();
    }

    /// Marks what this space evaluates next as shown to `peer` alone.
    pub(super) fn display(&self, peer: &Peer) -> Display<'_> {
        if self.remote.borrow_mut().begin(peer, true) {
            // Another viewer's images can be at other cuts of these spaces.
            let mut observed = self.observed.borrow_mut();
            observed.retain(|_, observation| observation.cut.image().is_none());
        }
        Display(self)
    }

    /// A selected and a complete read share a local snapshot. A space the
    /// first read used can be busy or closed for just one of them. A space
    /// that only the complete read asks for cannot prevent comparison.
    pub(super) fn comparable(&self, asked: &std::collections::BTreeSet<Space>) -> bool {
        asked.is_disjoint(&self.busy_sources.borrow())
            && asked.is_disjoint(&self.remote.borrow().closed)
    }

    /// Whether the current event cannot settle before an image arrives, or
    /// needs one from a host that cannot be reached.
    pub(super) fn awaits_image(&self) -> bool {
        let remote = self.remote.borrow();
        !remote.missing.is_empty() || !remote.touched.is_disjoint(&self.busy_sources.borrow())
    }

    /// Classifies a failure in a world whose remote values are withheld. A
    /// failure after a read of one says nothing about the event, so it stays
    /// unsettled.
    pub(super) fn unread(
        &self,
        world: &commonfabric_core_exec::World,
        class: crate::protocol::ReasonClass,
    ) -> crate::protocol::ReasonClass {
        let Some(space) = world.withheld.read() else {
            return class;
        };
        self.busy_sources.borrow_mut().insert(space);
        crate::protocol::ReasonClass::Unavailable
    }

    /// Classifies a failure to reproduce what the viewer saw. What they saw
    /// can include remote values that this evaluation withholds.
    pub(super) fn unshown(
        &self,
        class: crate::protocol::ReasonClass,
    ) -> crate::protocol::ReasonClass {
        let remote = self.remote.borrow();
        if remote.touched.is_empty() {
            return class;
        }
        self.busy_sources.borrow_mut().extend(&remote.touched);
        crate::protocol::ReasonClass::Unavailable
    }

    // A retry takes a local source at its latest cut. An image keeps its
    // cut until a newer one arrives, which also refreshes the view.
    fn disagree(&self, directory: &super::Reach, provider: Space, cuts: [&SourceCut; 2]) {
        let mut remote = self.remote.borrow_mut();
        if remote.display
            && let Some(directory) = directory.upgrade()
        {
            let mut images = cuts.into_iter().filter_map(SourceCut::image).peekable();
            if images.peek().is_some() {
                images.for_each(|image| remote.outdated(directory.remote.as_ref(), image));
                return;
            }
        }
        self.busy_sources.borrow_mut().insert(provider);
    }

    /// Records the image's own cut and every cut it was computed from.
    fn record_image(
        &self,
        directory: &super::Reach,
        space: Space,
        image: &Arc<ExportImage>,
    ) -> Option<()> {
        let cut = SourceCut::Remote(Arc::downgrade(image));
        for basis in std::iter::once(image.basis(space)).chain(image.sources.iter().cloned()) {
            let cut = cut.clone();
            self.record_observation(directory, space, Observation { cut, basis })?;
        }
        Some(())
    }
}

/// Reader-specific bindings for one immutable source cut. A new source
/// head invalidates both the authorization and the prepared inputs.
pub(in crate::directory) struct Foreign {
    pub(in crate::directory) space: Space,
    head: Weak<PublishedSpaceHead>,
    program: Program,
    identity: Arc<SpaceIdentity>,
    audience: Label,
    expiry: ProviderExpiry,
    exports: Option<PreparedExports>,
    rows: Vec<ProviderRow>,
    /// The relations of which `rows` has every row that the reader can have.
    complete: std::collections::BTreeSet<RelationId>,
    policy: BrowserPolicy,
    classes: BTreeMap<u32, Label>,
    members: Option<Vec<commonfabric_core_exec::runtime::SpaceMember>>,
}

/// Rules, wishes and nested instances supply inputs beyond the stored rows.
/// Cache only the requested exports, with their component labels, and recheck
/// the reader's clearance on every delivery.
#[derive(Default)]
struct PreparedExports {
    // A spread can read from several declaring plans. Keep its upstream
    // observations for invalidation without treating it as a scalar cache.
    dependencies_only: bool,
    /// The prepared values, and whether each is plain
    /// ([`crate::exec_core::composition::Exported`]).
    fields: BTreeMap<String, (client::views::Field, bool)>,
    homes: BTreeMap<Space, Option<Weak<crate::exec_core::roots::Snapshot>>>,
    sources: BTreeMap<Space, Observation>,
    /// Spaces read through images. A new image reaches this reader, but the
    /// prepared fields answer no later read.
    remote: std::collections::BTreeSet<Space>,
    /// All spaces that the provider read, also where it got no value.
    read: std::collections::BTreeSet<Space>,
    /// The most levels that the provider had open below its own.
    levels: usize,
    #[cfg(test)]
    after_read: RefCell<Option<crate::protocol::EventMessage>>,
}

impl PreparedExports {
    // Preserve the exact cuts used to build the fields, even if a head
    // advances between validation and commit.
    fn record_sources(&self, live: &Live, provider: Space) -> Option<()> {
        let directory = &live.application.directory;
        for source in self.sources.values() {
            live.notes
                .record_observation(directory, provider, source.clone())?;
        }
        Some(())
    }

    /// A prepared value that read a space on the current path, or that has more
    /// levels than fit below `trail`, would answer an edge that a cold read
    /// cuts. Both must give the same result.
    fn crosses(&self, notes: &ReadNotes, trail: &Trail) -> bool {
        let held = notes.held.borrow();
        !trail.holds(self.levels) || held.iter().any(|space| self.sources.contains_key(space))
    }

    fn current(&self, worker: &Worker) -> bool {
        self.homes
            .iter()
            .all(|(&id, old)| match (old, worker.homes.get(id)) {
                (Some(old), Some(current)) => old.ptr_eq(&Arc::downgrade(&current)),
                (None, None) => true,
                _ => false,
            })
            && self.sources.iter().all(|(&id, old)| {
                worker
                    .directory
                    .upgrade()
                    .filter(|directory| directory.admit_local(id).is_ok())
                    .and_then(|directory| directory.heads.get(id))
                    .is_some_and(|current| old.cut.is_head(&current))
            })
    }
}

// Keep only keys for durable rows. Defaults and bound input columns
// exist only in the authenticated provider projection.
enum ProviderRow {
    Stored(RelationKey, [u8; 32]),
    Bound(Box<ConfirmedRow>),
}

impl ProviderRow {
    fn pin(head: &PublishedSpaceHead, lineage: LineageId, entry: ConfirmedRow) -> Self {
        let key = RelationKey {
            lineage,
            relation: entry.relation,
        };
        if let Some(source) = head.root.relation(key)
            && let Some(slot) = source.slot(&entry.row.id)
            && source.unindexed_row(slot).as_ref() == Some(&entry.row)
        {
            return Self::Stored(key, entry.row.id);
        }
        Self::Bound(Box::new(entry))
    }

    fn read(&self, head: &PublishedSpaceHead) -> Option<ConfirmedRow> {
        match self {
            Self::Stored(key, id) => {
                let source = head.root.relation(*key)?;
                Some(ConfirmedRow {
                    relation: key.relation,
                    row: source.unindexed_row(source.slot(id)?)?,
                })
            }
            Self::Bound(entry) => Some((**entry).clone()),
        }
    }
}

impl Foreign {
    pub(in crate::directory) fn upstream(&self) -> impl Iterator<Item = Space> + '_ {
        self.exports.iter().flat_map(|e| {
            e.sources
                .keys()
                .chain(e.homes.keys())
                .chain(&e.remote)
                .chain(&e.read)
                .copied()
        })
    }

    /// Whether it holds values, and not only what they depend on.
    pub(in crate::directory) fn answers(&self) -> bool {
        let exports = self.exports.as_ref();
        exports.is_none_or(|exports| !exports.dependencies_only)
    }

    pub(in crate::directory) fn current(&self, head: Option<&Arc<PublishedSpaceHead>>) -> bool {
        head.is_some_and(|head| self.head.ptr_eq(&Arc::downgrade(head)))
            && self.expiry.0.is_none_or(|end| end >= (now() / 1000) as i64)
    }
    fn frame(&self, head: &PublishedSpaceHead, peer: &Peer) -> Option<(Frame, LabelDictionary)> {
        let mut labels = LabelDictionary::new();
        labels.advance_positions(head.position).ok()?;
        let classes = self
            .classes
            .iter()
            .map(|(&id, label)| Some((id, labels.intern(label.clone()).ok()?)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let mut policy = self.policy.clone();
        policy.time = now() / 1000;
        let declaration = self.program.declaration();
        let plan = declaration.plan.executable();
        let rows = self
            .rows
            .iter()
            .map(|row| row.read(head))
            .collect::<Option<Vec<_>>>()?;
        let session = BrowserSession {
            principal: did(&peer.session.principal.0),
            id: peer.id.to_vec(),
        };
        let (caller, _) = policy.session(&session, 0, &labels).ok()?;
        let missing = client::MissingTarget::Gone {
            loaded: &|r| self.complete.contains(&r),
            reader: caller.clearance(),
        };
        let mut world =
            client::materialize_with(&policy, plan, rows, &mut labels, &classes, missing).ok()?;
        let id = Id::from_bytes(policy.instance);
        inputs::attach(plan, &policy, &mut world)?;
        Frame::prepare(plan, &mut world, &mut labels).ok()?;
        world.wishes.reset(head.space);
        Some((
            Frame::directory(
                self.program.hash,
                id,
                session,
                caller,
                world,
                head.root.positions().space_position,
            ),
            labels,
        ))
    }
}

#[derive(Clone)]
pub(crate) struct Program {
    assets: std::sync::Arc<PlanAssets>,
    hash: PlanHash,
    lock: PlanLock,
    name: String,
}

struct QueryPlan {
    assets: Arc<PlanAssets>,
    hash: PlanHash,
    identity: Option<Arc<SpaceIdentity>>,
}

impl commonfabric_core_exec::eval::member::SourcePlan for QueryPlan {
    fn plan(&self) -> commonfabric_core_exec::VerifiedPlan<'_> {
        self.assets.entries[&self.hash].installed.verified()
    }

    fn identity(&self) -> Option<&SpaceIdentity> {
        self.identity.as_deref()
    }
}

impl Program {
    pub(crate) fn query_plan(
        &self,
        identity: Option<&Arc<SpaceIdentity>>,
    ) -> std::rc::Rc<dyn commonfabric_core_exec::eval::member::SourcePlan> {
        std::rc::Rc::new(QueryPlan {
            assets: self.assets.clone(),
            hash: self.hash,
            identity: identity.cloned(),
        })
    }
}

fn root_prefix(path: &str) -> Option<&str> {
    if let Some(hash) = path.find('#') {
        let tail = &path[hash + 1..];
        let end = tail.find(['/', '.'])?;
        Some(&path[..hash + 1 + end])
    } else {
        path.rsplit_once('.').map(|(root, _)| root)
    }
}

/// Finds the name of a pattern by what it exports and takes. The lock names these
/// for the pattern alone.
fn exported_name<'a>(plan: &'a ExecutablePlan, lock: &'a PlanLock) -> Option<&'a str> {
    let root_view = crate::http::root_view(plan);
    if let Some(root) = lock.views.active.iter().find_map(|(path, n)| {
        let id = ViewId(*n);
        (plan.interface.outputs.contains_key(&id)
            || plan.interface.presentations.contains_key(&id)
            || root_view == Some(id))
        .then(|| root_prefix(path))?
    }) {
        return Some(root);
    }
    let taken = lock.exports.active.iter().find_map(|(path, n)| {
        let rest = path
            .strip_prefix("verb:")
            .filter(|_| plan.interface.verbs.contains_key(&VerbId(*n)))
            .or_else(|| {
                path.strip_prefix("input:")
                    .filter(|_| plan.inputs.contains_key(&InputId(*n)))
            })?;
        root_prefix(rest)
    });
    // A pattern can have no input and no verb. A plan has no view of another
    // pattern that the lock names.
    let drawn = |(path, n): (&'a String, &u32)| {
        let has = plan.views.contains_key(&ViewId(*n));
        has.then(|| root_prefix(path))?
    };
    taken.or_else(|| lock.views.active.iter().find_map(drawn))
}

fn declaration_name<'a>(plan: &'a ExecutablePlan, lock: &'a PlanLock) -> Option<&'a str> {
    if let Some(root) = exported_name(plan, lock) {
        return Some(root);
    }
    if let Some((root, _, _, _)) = crate::exec_core::cursor::singletons(plan, lock).next() {
        return Some(root);
    }
    lock.relations.active.iter().find_map(|(path, n)| {
        plan.relations
            .contains_key(&RelationId(*n))
            .then(|| root_prefix(path))?
    })
}

impl Program {
    pub(super) fn load(live: &Live, p: &InstancePlan) -> Option<Self> {
        Self::read(live, p).ok()
    }

    /// Loads the version that an instance runs, or says why it cannot.
    fn read(live: &Live, p: &InstancePlan) -> HostResult<Self> {
        let assets = live.application.assets(live.core.store(), p.hash)?;
        let lock = p
            .lock
            .as_ref()
            .ok_or("The space has no lock for its plan")?;
        let program = Self::installed(assets, p.hash, lock);
        Ok(program.ok_or("The lock of its plan does not name its pattern")?)
    }

    pub(crate) fn installed(
        assets: std::sync::Arc<PlanAssets>,
        hash: PlanHash,
        bytes: &[u8],
    ) -> Option<Self> {
        let plan = assets.entries.get(&hash)?.installed.verified();
        let lock = PlanLock::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let name = declaration_name(plan.executable(), &lock)?.to_owned();
        Some(Self {
            assets,
            hash,
            lock,
            name,
        })
    }

    /// The program of the pattern that a place of this one names.
    pub(crate) fn part(&self, place: SubPlanUseId) -> Option<Self> {
        match self.declaration().plan.sub_plans.get(&place)?.target {
            SubPlanTarget::Plan { hash } => self.with(hash),
            SubPlanTarget::Reference { .. } => None,
        }
    }

    /// The program of another pattern of the same source.
    pub(super) fn with(&self, hash: PlanHash) -> Option<Self> {
        let plan = self.assets.entries.get(&hash)?.installed.verified();
        let name = declaration_name(plan.executable(), &self.lock)?.to_owned();
        Some(Self {
            assets: self.assets.clone(),
            hash,
            lock: self.lock.clone(),
            name,
        })
    }

    /// The plans of this source, each with what it needs to run.
    pub(super) fn plans(&self) -> impl Iterator<Item = (PlanHash, &Arc<PlanAssets>)> {
        self.assets.entries.keys().map(|&hash| (hash, &self.assets))
    }

    /// Finds the pattern of this source that had the plan `earlier` in another
    /// version of it. A source cannot link its own plan.
    pub(super) fn successor(&self, earlier: &VerifiedPlan) -> Option<Self> {
        let lineage = self.declaration().plan.header.lineage;
        let name = exported_name(earlier.executable(), &self.lock)?;
        let (&hash, _) = self.assets.entries.iter().find(|&(&hash, asset)| {
            let plan = asset.installed.verified();
            hash != self.hash
                && plan.header.lineage == lineage
                && exported_name(plan.executable(), &self.lock) == Some(name)
        })?;
        self.with(hash)
    }

    pub(crate) fn input_name(&self, id: InputId) -> Option<&str> {
        let prefix = format!("input:{}.", self.name);
        self.lock.exports.active.iter().find_map(|(name, &number)| {
            (number == id.0)
                .then(|| name.strip_prefix(&prefix))
                .flatten()
        })
    }

    /// Resolves both the member operations and the compiler's scalar parameters
    /// from one checked projection of this occurrence.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn project_input(
        &self,
        input: &str,
        mark: &commonfabric_core_kernel::TimedLabel,
        site: crate::exec_core::composition::ReferenceSite,
        provider: &Program,
        frame: &Frame,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        source: Option<&mut LabelDictionary>,
        world: &mut World,
        session: &commonfabric_core_exec::cfc::Session,
    ) -> HostResult<BTreeMap<InputId, commonfabric_core_exec::Datum>> {
        let reader = self.declaration();
        let id = site.handle;
        let interface = site.interface;
        frame.project_reference(
            &reader.plan,
            site,
            &provider.declaration(),
            || provider.query_plan(None),
            identity,
            labels,
            source.map(|labels| (labels, RowOrigin::Here)),
            world,
            session,
        )?;
        reader.input_arguments(input, id, interface, mark, labels, world)
    }

    /// Projected fields of a space-qualified handle enter the same
    /// parameters as fields read from a provider in the current space.
    pub(crate) fn external_arguments(
        &self,
        id: Id,
        interface: InterfaceId,
        labels: &mut LabelDictionary,
        world: &mut World,
    ) -> HostResult<BTreeMap<InputId, commonfabric_core_exec::Datum>> {
        let plan = self.declaration().plan;
        let mut arguments = BTreeMap::new();
        for (&input, slot) in &plan.inputs {
            if commonfabric_core_exec::space_instance::instance_interface(&plan, slot)
                != Some(interface)
            {
                continue;
            }
            let Some((key, field)) = world.inputs.get(&input) else {
                continue;
            };
            let named = world.rows.get(key).and_then(|row| row.fields.get(field));
            if named.is_some_and(|v| *v.value == Value::Reference(Reference::Handle(id)))
                && let Some(name) = self.input_name(input)
                && let Some(mark) = world
                    .stored_label(key, *field, labels)
                    .map_err(|_| "Unreadable input")?
            {
                arguments.extend(
                    self.declaration()
                        .input_arguments(name, id, interface, &mark, labels, world)?,
                );
            }
        }
        Ok(arguments)
    }

    pub(crate) fn declaration(&self) -> Declaration<'_> {
        Declaration {
            plan: self.assets.entries[&self.hash].installed.verified(),
            lock: &self.lock,
            name: &self.name,
        }
    }
}

impl Projection {
    /// A reference shows the session's role. An audit repeats the role that
    /// the signed page displayed.
    fn reference_role(&self, peer: &Peer) -> Option<commonfabric_core_exec::space_instance::Role> {
        let role = self.policy.viewer_role?;
        Some(if self.historical.is_some() {
            role
        } else {
            role.min(peer.verified.cap())
        })
    }

    pub(super) fn portable_classes(&self, rows: &[ConfirmedRow]) -> Option<BTreeMap<u32, Label>> {
        rows.iter()
            .flat_map(|r| {
                r.row
                    .field_labels
                    .values()
                    .chain([&r.row.labels.existence, &r.row.labels.derived])
            })
            .chain(self.policy.bindings.values())
            .map(|&id| {
                Some((
                    id,
                    bindings::portable(cursor::resolved_class(&self.classes, id)?)?,
                ))
            })
            .collect()
    }

    pub(super) fn frame(&mut self, hash: PlanHash) -> Option<Frame> {
        let (session, _) = self.policy.session(&self.session, 0, &self.labels).ok()?;
        Some(Frame::directory(
            hash,
            Id::from_bytes(self.policy.instance),
            self.session.clone(),
            session,
            std::mem::take(&mut self.world),
            self.positions.space,
        ))
    }
}

/// The sources first requested during a load comparison.
#[derive(Default)]
pub(super) struct Comparison {
    sources: BTreeMap<Space, CheckedSource>,
    republished: bool,
}

/// What the first lookup found, including a turn kept in `ReadNotes::sources`.
enum CheckedSource {
    Reserved,
    Busy,
    Closed,
}

/// Keeps the same source turns for the narrow and full reads of a view or event.
/// A source that was busy stays busy for this comparison. Turns that the
/// caller lent the view belong to it after the comparison too.
pub(super) struct CheckedSources<'a>(&'a ReadNotes);

impl<'a> CheckedSources<'a> {
    pub(super) fn new(notes: &'a ReadNotes) -> Self {
        assert!(
            notes
                .checked_sources
                .replace(Some(Default::default()))
                .is_none()
        );
        Self(notes)
    }

    /// Loading a second relation can publish a new head at the same position.
    /// The first read then saw two heads and the caller already owes a retry.
    /// Compare both loads with the conflict visible from the first reference.
    pub(super) fn republished(&self) -> bool {
        self.0
            .checked_sources
            .borrow()
            .as_ref()
            .unwrap()
            .republished
    }
}

impl Drop for CheckedSources<'_> {
    fn drop(&mut self) {
        let mut sources = self.0.sources.borrow_mut();
        for space in self.0.checked_sources.take().unwrap().sources.keys() {
            sources.remove(space);
        }
    }
}

/// The turn of another space for one read. A turn that the evaluation was lent
/// goes back to it, because a later read can need the same space.
pub(super) struct SourceTurn<'a> {
    turn: Option<super::super::create::Turn>,
    lender: Option<&'a ReadNotes>,
}

impl std::ops::Deref for SourceTurn<'_> {
    type Target = super::super::create::Turn;

    fn deref(&self) -> &Self::Target {
        self.turn.as_ref().expect("source turn")
    }
}

impl Drop for SourceTurn<'_> {
    fn drop(&mut self) {
        if let Some(lender) = self.lender
            && let Some(turn) = self.turn.take()
        {
            lender.sources.borrow_mut().insert(turn.id, turn);
        }
    }
}

/// The spaces that a view opened together before it reads them. Each is
/// reserved from the time all are open until its last read, so that no other
/// work on the space can make it busy in between.
struct OpenedSources<'a> {
    notes: &'a ReadNotes,
    /// How many reads of each space are still to come.
    reads: BTreeMap<Space, usize>,
}

impl OpenedSources<'_> {
    /// Gives `space` back after the last read that was planned.
    fn finish(&mut self, space: Space) {
        if let Some(reads) = self.reads.get_mut(&space) {
            *reads -= 1;
            if *reads == 0 {
                self.reads.remove(&space);
                self.notes.sources.borrow_mut().remove(&space);
            }
        }
    }
}

impl Drop for OpenedSources<'_> {
    fn drop(&mut self) {
        let mut sources = self.notes.sources.borrow_mut();
        for space in self.reads.keys() {
            sources.remove(space);
        }
    }
}

impl Live {
    // A cold miss may need installation metadata. The lookup gives the turn
    // back before the consumer is evaluated, even on refusal.
    pub(super) fn source(&self, space: Space) -> Option<SourceTurn<'_>> {
        let source = self.acquire_source(space)?;
        self.observe(space)?;
        Some(source)
    }

    pub(super) fn acquire_source(&self, space: Space) -> Option<SourceTurn<'_>> {
        let notes = &self.notes;
        notes.remote_dependencies.borrow_mut().insert(space);
        let directory = self.application.directory.upgrade()?;
        let reservation = notes.sources.borrow_mut().remove(&space);
        let mut comparison = notes.checked_sources.borrow_mut();
        let mut checked = comparison.as_mut().map(|check| &mut check.sources);
        let reserved = reservation.is_some() || checked.is_some();
        let mut turn = if let Some(turn) = reservation {
            turn
        } else {
            let previous = checked.as_ref().and_then(|sources| sources.get(&space));
            if matches!(previous, Some(CheckedSource::Closed)) {
                notes.remote.borrow_mut().closed.insert(space);
                return None;
            }
            let Some(turn) = previous
                .is_none()
                .then(|| directory.available(space).ok())
                .flatten()
            else {
                if let Some(sources) = checked.as_mut() {
                    sources.insert(space, CheckedSource::Busy);
                }
                // A gate refusal also leaves the source unavailable. Treating
                // it as absent would let a handler commit the wrong state.
                notes.busy_sources.borrow_mut().insert(space);
                if let Some(blocked) = notes.blocked.borrow_mut().get_mut(&space) {
                    blocked.obstacles.insert(space);
                }
                notes.remote.borrow_mut().lacking.insert(space);
                return None;
            };
            if let Some(sources) = checked.as_mut() {
                sources.insert(space, CheckedSource::Reserved);
            }
            turn
        };
        if turn.slot.wake(&directory, space).is_err() {
            if let Some(sources) = checked.as_mut() {
                sources.insert(space, CheckedSource::Closed);
            }
            notes.remote.borrow_mut().closed.insert(space);
            return None;
        }
        Some(SourceTurn {
            turn: Some(turn),
            lender: reserved.then_some(notes),
        })
    }

    /// A commit in one of `spaces`, which a provider has read, changes what this
    /// space reads from the provider too.
    fn read_through(&self, spaces: &std::collections::BTreeSet<Space>) {
        let mut asked = self.notes.remote_dependencies.borrow_mut();
        asked.extend(spaces);
    }

    /// Whether a view for `peer` has to open `space` here to read it.
    fn opens(&self, peer: &Peer, space: Space) -> bool {
        let notes = &self.notes;
        space != self.core.space_id()
            && peer.verified.covers(&space)
            && !notes.held.borrow().contains(&space)
            && !notes.sources.borrow().contains_key(&space)
            && !notes
                .checked_sources
                .borrow()
                .as_ref()
                .is_some_and(|check| check.sources.contains_key(&space))
            && self
                .application
                .directory
                .upgrade()
                .is_some_and(|directory| {
                    directory.heads.get(space).is_none() && !directory.elsewhere(space)
                })
    }

    /// Opens the spaces of `reads` at the same time if there are several. It
    /// decides nothing: a read opens a space that is missing here, and reports
    /// why it cannot.
    fn open_together(&self, reads: BTreeMap<Space, usize>) -> OpenedSources<'_> {
        let notes = &self.notes;
        let mut opened = OpenedSources {
            notes,
            reads: BTreeMap::new(),
        };
        if notes.held.borrow().len() < super::super::wave::MAX_DERIVATION_HOPS
            && reads.len() > 1
            && let Some(directory) = self.application.directory.upgrade()
        {
            let spaces: Vec<_> = reads.keys().copied().collect();
            for turn in directory.wake_together(&spaces) {
                if let Some(checked) = notes.checked_sources.borrow_mut().as_mut() {
                    checked.sources.insert(turn.id, CheckedSource::Reserved);
                } else {
                    opened.reads.insert(turn.id, reads[&turn.id]);
                }
                notes.sources.borrow_mut().insert(turn.id, turn);
            }
        }
        opened
    }

    /// Marks a provider as busy if a space it asked for could not be read, and
    /// returns whether it did.
    fn blocked_by(&self, provider: Space, read: &Attempt) -> bool {
        let mut attempt = Attempt::default();
        attempt.swap(&self.notes);
        let blocked = attempt.add(self.core.space_id(), provider, read);
        attempt.swap(&self.notes);
        blocked
    }

    pub(super) fn observe(&self, space: Space) -> Option<Arc<PublishedSpaceHead>> {
        let head = self.application.directory.upgrade()?.heads.get(space)?;
        self.record_head(space, &head)?;
        Some(head)
    }

    pub(in crate::directory) fn record_head(
        &self,
        space: Space,
        head: &Arc<PublishedSpaceHead>,
    ) -> Option<()> {
        self.notes.record_observation(
            &self.application.directory,
            space,
            Observation {
                cut: SourceCut::local(head),
                basis: head.basis(),
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn project_handle(
        &self,
        peer: &Peer,
        host: &mut Frame,
        reader: &commonfabric_core_exec::VerifiedPlan,
        edge: (Id, InterfaceId, &mut commonfabric_core_kernel::TimedLabel),
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
        (labels, dependencies): (&mut LabelDictionary, &mut std::collections::BTreeSet<Space>),
        trail: &Trail,
    ) -> Option<HostResult<ProviderExpiry>> {
        if let Some(address) = external {
            let (handle, interface, known) = edge;
            if !peer.verified.covers(&address.space) || address.space == self.core.space_id() {
                return None;
            }
            let (worker, notes) = (&self.application, &self.notes);
            if !notes.follows(address.space) {
                return ended();
            }
            let Some(trail) = &trail.leave(*address.instance.as_bytes()) else {
                return ended();
            };
            notes.remote_dependencies.borrow_mut().insert(address.space);
            let key = (peer.id, handle, reader.hash(), interface);
            let directory = worker.directory.upgrade()?;
            // The files of a space that left can still be open here.
            if directory.elsewhere(address.space) {
                return self.project_remote(
                    &directory,
                    peer,
                    host,
                    reader,
                    (handle, interface, known),
                    address,
                    labels,
                    trail,
                );
            }
            if let Some(source) = notes.foreign.borrow().get(&key)
                && let Some(head) = directory.heads.get(address.space)
                && source.current(Some(&head))
                && source.answers()
                && directory.admit_local(address.space).is_ok()
                && source
                    .exports
                    .as_ref()
                    .is_none_or(|exports| !exports.crosses(notes, trail) && exports.current(worker))
                && (!reader.reads_space_members() || source.members.is_some())
            {
                self.record_head(address.space, &head)?;
                if !peer.active() || peer.verified.live(now()).is_err() {
                    return None;
                }
                let own = peer.own_role(&head.roles);
                let access = if peer.shares(&source.audience, host.session.clearance()) {
                    peer.access_by(&address.space, &head.roles)
                } else {
                    SpaceAccess::new(own, false)
                };
                let Some(access) = access else {
                    own?;
                    host.world
                        .project_sender(handle, &did(&peer.session.principal.0), labels)
                        .ok()?;
                    return None;
                };
                let audience = labels.intern(source.audience.clone()).ok()?;
                *known = audience.clone();

                let site = crate::exec_core::composition::ReferenceSite {
                    selected: None,
                    handle,
                    interface,
                    audience: audience.clone(),
                    path: Label::default(),
                    access,
                };
                if let Some(exports) = &source.exports {
                    exports.record_sources(self, address.space)?;
                    let mut dependencies = notes.remote_dependencies.borrow_mut();
                    dependencies.extend(&exports.read);
                    drop(dependencies);
                    trail.reach(exports.levels);
                    #[cfg(test)]
                    if let Some(write) = exports.after_read.take() {
                        advance_source(worker, peer, write).unwrap();
                    }
                    let pd = source.program.declaration();
                    if let Err(error) = Frame::project_exports(
                        reader,
                        site,
                        &pd.plan,
                        &did(&peer.session.principal.0),
                        true,
                        labels,
                        &mut host.world,
                        &host.session,
                        |name, ty, shape, _, labels| {
                            let schema = if shape.is_some() { reader } else { &pd.plan };
                            let (field, plain) =
                                exports.fields.get(name).ok_or("Uncached member")?;
                            let value = field
                                .restore(schema, ty, labels)
                                .map_err(|error| format!("Invalid cached projection: {error:?}"))?;
                            Ok(Ok(Exported {
                                value,
                                rows: Default::default(),
                                plain: *plain,
                            }))
                        },
                    ) {
                        return Some(Err(error));
                    }
                } else {
                    let (frame, mut dictionary) = source.frame(&head, peer)?;
                    if let Err(error) = frame.project_reference(
                        reader,
                        site,
                        &source.program.declaration(),
                        || source.program.query_plan(Some(&source.identity)),
                        &source.identity,
                        labels,
                        Some((&mut dictionary, RowOrigin::Elsewhere(handle))),
                        &mut host.world,
                        &host.session,
                    ) {
                        return Some(Err(error));
                    }
                }
                if reader.reads_space_members() {
                    let members = commonfabric_core_exec::runtime::MemberSnapshot::new(
                        source.members.as_deref()?,
                        audience,
                    );
                    host.world.instance_members.insert(
                        handle,
                        (did(&peer.session.principal.0).as_str().into(), members),
                    );
                }
                return Some(Ok(source.expiry));
            }
            let remote = self.acquire_source(address.space)?;
            let live = remote.slot.live.as_deref()?;
            let result = self.project_provider(
                peer,
                host,
                reader,
                (handle, interface, known),
                Some((live, address)),
                (labels, dependencies),
                trail,
            );
            // Loading a cold relation can republish the same batch. Record
            // the resulting head while we still own the provider turn.
            self.observe(address.space)?;
            result
        } else {
            let instance = *edge.0.as_bytes();
            let Some(trail) = trail.enter(instance) else {
                // The reason tells that the instance exists, as a value would.
                if let Some(target) = self.instance_plan(peer, instance, trail.branch) {
                    *edge.2 = labels.intern(target.existence.clone()).ok()?;
                }
                return ended();
            };
            let context = (labels, dependencies);
            self.project_provider(peer, host, reader, edge, None, context, &trail)
        }
    }

    /// The spaces a read crosses before it leaves this server.
    fn remote_path(&self) -> Vec<Space> {
        let mut path = self.notes.held.borrow().clone();
        path.push(self.core.space_id());
        path
    }

    /// Returns the image that shows `peer` a remote instance an event names,
    /// or `None` while one can still arrive. A refusal looks like an absent
    /// instance.
    pub(super) fn argument_image(
        &self,
        directory: &std::sync::Arc<crate::directory::Shared>,
        peer: &Peer,
        reader: &commonfabric_core_exec::VerifiedPlan,
        interface: InterfaceId,
        target: commonfabric_core_store::instances::ExternalInstance,
    ) -> Result<Option<Arc<ExportImage>>, crate::protocol::ReasonClass> {
        use crate::protocol::ReasonClass::{NotFound, Unavailable};
        let notes = &self.notes;
        if !peer.verified.covers(&target.space) || target.space == self.core.space_id() {
            return Err(NotFound);
        }
        // A page that shows the instance itself reads the same image.
        let path = self.remote_path();
        let above = path.len();
        let key = ImageKey::new(peer, target, reader, interface, path, above).ok_or(NotFound)?;
        let mut remote = notes.remote.borrow_mut();
        match remote.read(directory.remote.as_ref(), &key) {
            RemoteLookup::Ready(image) if image.visible() => Ok(Some(image)),
            RemoteLookup::Pending => Ok(None),
            RemoteLookup::Ready(_) | RemoteLookup::Refused => {
                // No other image can change this answer.
                remote.missing.clear();
                Err(NotFound)
            }
            RemoteLookup::Unavailable => {
                notes.busy_sources.borrow_mut().insert(target.space);
                Err(Unavailable)
            }
        }
    }

    /// Gives a handler a remote reference with the viewer's role, but not
    /// its values. Leaves a missing image for the caller to request.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn project_argument(
        &self,
        directory: &std::sync::Arc<crate::directory::Shared>,
        peer: &Peer,
        host: &mut Frame,
        reader: &commonfabric_core_exec::VerifiedPlan,
        (handle, interface): (Id, InterfaceId),
        target: commonfabric_core_store::instances::ExternalInstance,
        labels: &mut LabelDictionary,
    ) -> Result<(), crate::protocol::ReasonClass> {
        use crate::protocol::ReasonClass::Unavailable;
        let Some(image) = self.argument_image(directory, peer, reader, interface, target)? else {
            return Ok(());
        };
        // The handler reads the role and nothing the image was computed
        // from, so its receipt names this cut alone. A view that reads the
        // stored reference applies XSPACE-59 to the rest.
        self.notes
            .record_observation(
                &self.application.directory,
                target.space,
                Observation {
                    cut: SourceCut::Remote(Arc::downgrade(&image)),
                    basis: image.basis(target.space),
                },
            )
            .ok_or(Unavailable)?;
        let audience = labels.intern(image.audience.clone()).map_err(|error| {
            eprintln!("Cannot load the readers of a remote argument: {error:?}");
            Unavailable
        })?;
        let viewer = did(&peer.session.principal.0);
        host.world.instance_roles.insert(
            handle,
            (
                viewer.as_str().into(),
                Some(commonfabric_core_store::schema::Role::Reader),
                audience,
            ),
        );
        host.world.withheld.instance(handle, target.space);
        Ok(())
    }

    /// Projects an instance another server hosts from the image held here.
    /// An evaluation that can decide a commit gets a reference whose members
    /// it cannot read.
    #[allow(clippy::too_many_arguments)]
    fn project_remote(
        &self,
        directory: &std::sync::Arc<crate::directory::Shared>,
        peer: &Peer,
        host: &mut Frame,
        reader: &commonfabric_core_exec::VerifiedPlan,
        (handle, interface, known): (Id, InterfaceId, &mut commonfabric_core_kernel::TimedLabel),
        address: commonfabric_core_store::instances::ExternalInstance,
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<HostResult<ProviderExpiry>> {
        let notes = &self.notes;
        if !notes.remote.borrow().display {
            notes.remote.borrow_mut().touched.insert(address.space);
            host.world.withheld.instance(handle, address.space);
            return Some(Ok(ProviderExpiry(None)));
        }
        let path = self.remote_path();
        let key = ImageKey::new(peer, address, reader, interface, path, trail.outer())?;
        let lookup = notes
            .remote
            .borrow_mut()
            .read(directory.remote.as_ref(), &key);
        let RemoteLookup::Ready(image) = lookup else {
            return None;
        };
        // The provider ended at the levels that were left for it (XSPACE-59). Its
        // image takes no stack here.
        trail.reach(image.levels);
        {
            let held = notes.held.borrow();
            let mut cuts = notes.cuts.borrow_mut();
            let own = self.core.space_id();
            let mut cycles = image
                .sources
                .iter()
                .map(|source| source.space_id)
                .filter(|space| *space == own || held.contains(space))
                .peekable();
            if cycles.peek().is_some() {
                cuts.extend(cycles);
                return ended();
            }
        }
        notes.record_image(&self.application.directory, address.space, &image)?;
        image.project(
            peer,
            reader,
            &mut host.world,
            &host.session,
            (address.space, handle, interface, known),
            labels,
        )?;
        Some(Ok(ProviderExpiry(None)))
    }

    // A wrapper keeps its handle while each field is evaluated by the
    // instance that declares it, with that instance's schema and labels. If
    // one of them cannot be read, `known` is the label of the inputs that lead
    // to it, and the reason carries that label.
    #[allow(clippy::too_many_arguments)]
    fn project_inherited(
        &self,
        peer: &Peer,
        reader: &commonfabric_core_exec::VerifiedPlan,
        instance: Space,
        origin: RowOrigin,
        wrapper: (
            &Frame,
            &mut LabelDictionary,
            &mut std::collections::BTreeSet<Space>,
        ),
        site: crate::exec_core::composition::ReferenceSite,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        labels: &mut LabelDictionary,
        trail: &Trail,
        known: &mut commonfabric_core_kernel::TimedLabel,
    ) -> Option<HostResult<ProviderExpiry>> {
        let contract = reader.interface.requires.get(&site.interface)?;
        let person = self.path_reader(peer, trail.branch);
        let member = |name: &ExportName| {
            self.member_owner_with(peer, &person, instance, name, None, trail.branch)
                .ok()
        };
        world.member_queries.remove(&(site.handle, site.interface));
        let mut owners = BTreeMap::new();
        for (&query, required) in &contract.queries {
            if matches!(
                reader.types[required.row_type.0 as usize],
                TypeDef::Row { .. }
            ) {
                continue;
            }
            let passed = member(&required.name)?;
            wrapper.2.extend(&passed.path);
            let Some((owner, installed)) = passed.owner else {
                let known = passed_on(labels, &site.audience, passed.label).ok()?;
                unavailable_query(
                    world,
                    (site.handle, site.interface),
                    query,
                    &known,
                    UnavailableReason::Refused,
                );
                continue;
            };
            if owner != instance && installed.existence != Default::default() {
                *known = passed_on(labels, &site.audience, passed.label).ok()?;
                return None;
            }
            owners
                .entry(owner)
                .or_insert_with(|| (installed, passed.label, MemberSelection::default()))
                .2
                .queries
                .insert(query);
        }
        for (&field, required) in &contract.outputs {
            let passed = member(&required.name)?;
            wrapper.2.extend(&passed.path);
            let Some((owner, installed)) = passed.owner else {
                let slot = (site.handle, site.interface, Some(field));
                let audience = passed_on(labels, &site.audience, passed.label).ok()?;
                world.member_values.remove(&slot);
                world.member_unavailable.insert(
                    slot,
                    commonfabric_core_exec::Datum::new(Value::Bool(true), audience),
                );
                continue;
            };
            if owner != instance && installed.existence != Default::default() {
                *known = passed_on(labels, &site.audience, passed.label).ok()?;
                return None;
            }
            owners
                .entry(owner)
                .or_insert_with(|| (installed, passed.label, MemberSelection::default()))
                .2
                .fields
                .insert(field);
        }
        // The role does not depend on the inputs that lead to the fields.
        let viewer = did(&peer.session.principal.0).as_str().into();
        world.instance_roles.insert(
            site.handle,
            (viewer, site.access.role(), site.audience.clone()),
        );
        let mut expiry = ProviderExpiry(None);
        let mut all = site.audience.clone();
        for (owner, (installed, path, fields)) in owners {
            *known = passed_on(labels, &site.audience, path.clone()).ok()?;
            all = passed_on(labels, &all, path.clone()).ok()?;
            wrapper.2.insert(owner);
            let program = Program::load(self, &installed)?;
            let mut nested;
            let extra;
            let (frame, source) = if owner == instance {
                (wrapper.0, &mut *wrapper.1)
            } else {
                let Some(trail) = trail.enter(owner) else {
                    let reference = (site.handle, site.interface);
                    let audience = passed_on(labels, &site.audience, path).ok()?;
                    unavailable_members(
                        world,
                        reference,
                        &fields,
                        &audience,
                        UnavailableReason::Error,
                    );
                    continue;
                };
                let labels = &mut LabelDictionary::new();
                let trail = trail.apart();
                let mut execution = self.execution();
                execution.capture = Some(Capture::Member);
                nested = execution.composed(
                    peer,
                    &installed,
                    labels,
                    &trail,
                    ProjectionFor::View(peer.limit(self).as_ref()),
                )?;
                expiry.include(nested.provider_expiry);
                wrapper.2.append(&mut nested.dependencies);
                extra = nested.frame(installed.hash)?;
                (&extra, &mut nested.labels)
            };
            if let Err(error) = frame.project_reference(
                reader,
                crate::exec_core::composition::ReferenceSite {
                    selected: Some(fields),
                    handle: site.handle,
                    interface: site.interface,
                    access: site.access,
                    audience: site.audience.clone(),
                    path,
                },
                &program.declaration(),
                || program.query_plan(Some(&self.application.identity)),
                &self.application.identity,
                labels,
                Some((source, origin)),
                world,
                session,
            ) {
                return Some(Err(error));
            }
        }
        // The caller finds out later whether a space that one of them reads was
        // in use, and not which one it was.
        *known = all;
        let name = ExportName {
            current: "[UI]".into(),
            former: Default::default(),
        };
        let passed = member(&name)?;
        wrapper.2.extend(&passed.path);
        let view = passed
            .owner
            .filter(|(owner, p)| *owner == instance || p.existence == Default::default())
            .map(|(_, p)| crate::http::web_view(&p.plan).is_some());
        let audience = passed_on(labels, &site.audience, passed.label).ok()?;
        Frame::project_view(world, site.handle, site.interface, &audience, view);
        Some(Ok(expiry))
    }

    /// Projects one external instance from this space, the last of `trail`, into
    /// a SpaceEngine world.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::directory) fn project_external_handle(
        &self,
        peer: &Peer,
        reader: &commonfabric_core_exec::VerifiedPlan,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        edge: (Id, InterfaceId, &mut commonfabric_core_kernel::TimedLabel),
        address: commonfabric_core_store::instances::ExternalInstance,
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<HostResult<ProviderExpiry>> {
        let (handle, interface, known) = edge;
        let readers = super::super::views::members_label(self);
        let Some(access) = peer.access_for(self, &readers, session.clearance()) else {
            peer.direct_read(self)?;
            if peer.verified.live(now()).is_ok() {
                world
                    .project_sender(handle, &did(&peer.session.principal.0), labels)
                    .ok()?;
            }
            return None;
        };
        if readers.confidentiality.iter().any(Vec::is_empty) {
            return None;
        }
        let audience = labels.intern(readers).ok()?;
        *known = audience.clone();
        let target = self.instance_plan(peer, *address.instance.as_bytes(), None)?;
        if target.existence != Default::default() {
            return None;
        }
        let provider = Program::load(self, &target)?;
        let pd = provider.declaration();
        let mut execution = self.execution();
        execution.capture = Some(Capture::Provider);
        let current = execution.project_with(
            peer.session.principal,
            Some(peer),
            *address.instance.as_bytes(),
            &target,
            true,
            &mut LabelDictionary::new(),
            None,
            peer.limit(self).as_ref(),
        )?;
        let Some(mut nested) = self.compose_projection(peer, &target, true, current, trail) else {
            return Some(Err("Provider composition failed".into()));
        };
        let frame = nested.frame(target.hash)?;
        let site = crate::exec_core::composition::ReferenceSite {
            selected: None,
            handle,
            interface,
            audience: audience.clone(),
            path: Label::default(),
            access,
        };
        let mut expiry = nested.provider_expiry;
        if target.plan.interface.delegate.is_some() {
            match self.project_inherited(
                peer,
                reader,
                *address.instance.as_bytes(),
                RowOrigin::Elsewhere(handle),
                (&frame, &mut nested.labels, &mut nested.dependencies),
                site,
                world,
                session,
                labels,
                trail,
                known,
            )? {
                Ok(inherited) => expiry.include(inherited),
                Err(error) => return Some(Err(error)),
            }
        } else if let Err(error) = frame.project_reference(
            reader,
            site,
            &pd,
            || provider.query_plan(Some(&self.application.identity)),
            &self.application.identity,
            labels,
            Some((&mut nested.labels, RowOrigin::Elsewhere(handle))),
            world,
            session,
        ) {
            return Some(Err(error));
        }
        if reader.reads_space_members() {
            let members = commonfabric_core_exec::runtime::MemberSnapshot::project(
                self.core.store(),
                &did(&peer.session.principal.0),
                labels,
            )
            .ok()?;
            world.instance_members.insert(
                handle,
                (did(&peer.session.principal.0).as_str().into(), members),
            );
        }
        Some(Ok(expiry))
    }

    /// Projects the last instance of `trail` into the world of its reader.
    #[allow(clippy::too_many_arguments)]
    fn project_provider(
        &self,
        peer: &Peer,
        host: &mut Frame,
        reader: &commonfabric_core_exec::VerifiedPlan,
        edge: (Id, InterfaceId, &mut commonfabric_core_kernel::TimedLabel),
        remote: Option<(&Live, commonfabric_core_store::instances::ExternalInstance)>,
        (labels, dependencies): (&mut LabelDictionary, &mut std::collections::BTreeSet<Space>),
        trail: &Trail,
    ) -> Option<HostResult<ProviderExpiry>> {
        let (handle, interface, known) = edge;
        let (live, id, external) = match remote {
            Some((live, address)) => (live, address.instance, Some(address)),
            None => (self, handle, None),
        };
        let readers = external.map(|_| super::super::views::members_label(live));
        let access = match &readers {
            Some(readers) => peer.access_for(live, readers, host.session.clearance()),
            None => peer.space_access(live),
        };
        let Some(access) = access else {
            peer.direct_read(live)?;
            if external.is_some() && peer.verified.live(now()).is_ok() {
                host.world
                    .project_sender(handle, &did(&peer.session.principal.0), labels)
                    .ok()?;
            }
            return None;
        };
        // SPACE-10 is implicit only inside the source. Guard availability
        // before checking the instance, including absent optional exports.
        let mut audience = if let Some(readers) = readers {
            if readers.confidentiality.iter().any(Vec::is_empty) {
                return None;
            }
            let audience = labels.intern(readers).ok()?;
            *known = audience.clone();
            audience
        } else {
            labels.public()
        };
        let target = live.instance_plan(peer, *id.as_bytes(), trail.branch)?;
        // The handle may not tell of a protected instance. The label of its
        // existence is this space's, and another space does not take it over.
        if target.existence != Default::default() {
            if external.is_some() {
                return None;
            }
            audience = labels.intern(target.existence.clone()).ok()?;
            *known = audience.clone();
        }
        let provider = Program::load(live, &target)?;
        let pd = provider.declaration();
        let mut cacheable = true;
        let mut exports = PreparedExports::default();
        if external.is_some()
            && (!target.plan.interface.requires.is_empty() || target.plan.reads_home())
        {
            for person in [Some(peer.session.principal), peer.verified.read_home()]
                .into_iter()
                .flatten()
            {
                exports.homes.insert(
                    person.0,
                    self.application
                        .homes
                        .get(person.0)
                        .as_ref()
                        .map(Arc::downgrade),
                );
            }
        }
        let mut nested = if let Some(address) = external {
            let mut execution = live.execution();
            execution.capture = Some(Capture::Provider);
            let current = execution.project_with(
                peer.session.principal,
                Some(peer),
                *id.as_bytes(),
                &target,
                true,
                &mut LabelDictionary::new(),
                None,
                peer.limit(live).as_ref(),
            )?;
            // Isolate this composition's reads from the provider's own events.
            let previous = live.notes.observed.take();
            let cuts = live.notes.cuts.take();
            let ((projection, attempt), levels) = trail.levels_of(|| {
                let loan = SourceLoan::new(&self.notes, self.core.space_id(), &live.notes);
                let projection = live.compose_projection(peer, &target, true, current, trail);
                exports.remote = loan.touched();
                (projection, loan.attempt())
            });
            exports.levels = levels;
            let cuts = live.notes.cuts.replace(cuts);
            cacheable &= !self.notes.absorb_cuts(self.core.space_id(), cuts);
            // Another read can reach what this one left out.
            cacheable &= !trail.full() && trail.holds(exports.levels);
            exports.sources = live.notes.observed.replace(previous);
            exports.read.extend(attempt.all());
            self.read_through(&exports.read);
            if self.blocked_by(address.space, &attempt) {
                return None;
            }
            exports.record_sources(self, address.space)?;
            let Some(projection) = projection else {
                return Some(Err("Provider composition failed".into()));
            };
            projection
        } else {
            let labels = &mut LabelDictionary::new();
            let mut execution = live.execution();
            execution.capture = Some(Capture::Member);
            execution.composed(
                peer,
                &target,
                labels,
                &trail.apart(),
                ProjectionFor::View(peer.limit(live).as_ref()),
            )?
        };
        let frame = nested.frame(target.hash)?;
        let members = if external.is_some() && reader.reads_space_members() {
            Some(
                commonfabric_core_exec::runtime::MemberSnapshot::project(
                    live.core.store(),
                    &did(&peer.session.principal.0),
                    labels,
                )
                .ok()?,
            )
        } else {
            None
        };
        let identity = live.application.identity.clone();
        let spread = target.plan.interface.delegate.is_some();
        let queried = reader.interface.requires[&interface].has_member_queries()
            || reader.reads_window(interface, None);
        let prepared = external.is_some() && (spread || nested.provider_rows.is_none());
        // Prepared values cannot answer a later query with different
        // arguments. Keep the upstream observations for invalidation.
        cacheable &= exports.remote.is_empty();
        cacheable &= !exports
            .homes
            .keys()
            .any(|&id| self.application.homes.waits(id));
        exports.dependencies_only = prepared && queried;
        let site = || crate::exec_core::composition::ReferenceSite {
            selected: None,
            handle,
            interface,
            audience: audience.clone(),
            path: Label::default(),
            access,
        };
        if spread && external.is_none() {
            let result = live.project_inherited(
                peer,
                reader,
                *id.as_bytes(),
                RowOrigin::Here,
                (&frame, &mut nested.labels, &mut nested.dependencies),
                site(),
                &mut host.world,
                &host.session,
                labels,
                trail,
                known,
            )?;
            match result {
                Ok(expiry) => nested.provider_expiry.include(expiry),
                Err(error) => return Some(Err(error)),
            }
            // Nothing else can fail here, and an event that names the instance
            // may do so whatever its inputs are.
            *known = audience.clone();
        } else if spread {
            let previous = live.notes.observed.take();
            let cuts = live.notes.cuts.take();
            let (result, attempt) = {
                let loan = SourceLoan::new(&self.notes, self.core.space_id(), &live.notes);
                let inherited = live.project_inherited(
                    peer,
                    reader,
                    *id.as_bytes(),
                    RowOrigin::Elsewhere(handle),
                    (&frame, &mut nested.labels, &mut nested.dependencies),
                    site(),
                    &mut host.world,
                    &host.session,
                    labels,
                    trail,
                    known,
                );
                exports.remote.append(&mut loan.touched());
                (inherited, loan.attempt())
            };
            let cuts = live.notes.cuts.replace(cuts);
            self.notes.absorb_cuts(self.core.space_id(), cuts);
            exports.dependencies_only = true;
            exports
                .sources
                .extend(live.notes.observed.replace(previous));
            exports.read.extend(attempt.all());
            self.read_through(&exports.read);
            if self.blocked_by(live.core.space_id(), &attempt) {
                return None;
            }
            exports.record_sources(self, live.core.space_id())?;
            match result? {
                Ok(expiry) => nested.provider_expiry.include(expiry),
                Err(error) => return Some(Err(error)),
            }
        } else if prepared && !queried {
            let mut counters = Default::default();
            if let Err(error) = Frame::project_exports(
                reader,
                site(),
                &pd.plan,
                &nested.session.principal,
                true,
                labels,
                &mut host.world,
                &host.session,
                |name, ty, shape, _, labels| {
                    let export = frame.export_member(
                        &pd,
                        &identity,
                        &mut nested.labels,
                        name,
                        shape,
                        &mut counters,
                    )?;
                    let export =
                        frame.with_rows(&pd, export, &identity, None, &mut nested.labels)?;
                    let export = match transfer_export(
                        export,
                        RowOrigin::Elsewhere(handle),
                        &nested.labels,
                        labels,
                        &audience,
                    )? {
                        Ok(export) => export,
                        // The cache holds values. It has no reason labels.
                        Err(reason) => {
                            cacheable = false;
                            return Ok(Err(reason));
                        }
                    };
                    let schema = if shape.is_some() { reader } else { &pd.plan };
                    // The scalar field cache does not encode occurrence IDs or rows.
                    if shape.is_some_and(|s| s.sequence) || !export.rows.is_empty() {
                        cacheable = false;
                        return Ok(Ok(export));
                    }
                    match client::views::Field::pack(schema, ty, &export.value, labels) {
                        Ok(field) => {
                            let prepared = (field, export.plain);
                            exports.fields.insert(name.to_owned(), prepared);
                        }
                        Err(_) => cacheable = false,
                    }
                    Ok(Ok(export))
                },
            ) {
                return Some(Err(error));
            }
        }
        // Only another read shows whether a space that could not be opened opens
        // now.
        cacheable &= exports.read.is_disjoint(&self.notes.remote.borrow().closed);
        // Values that cannot be reused still record what they read, so that a
        // commit in a leaf space reaches this reader.
        exports.dependencies_only |= !cacheable;
        if (cacheable || prepared)
            && !binding::is_unwanted()
            && let Some(address) = external
            && let Some(head) = self
                .application
                .directory
                .upgrade()?
                .heads
                .get(address.space)
            && head.root.positions().space_position == nested.positions.space
        {
            let rows = nested.provider_rows.take().unwrap_or_default();
            let classes = nested.portable_classes(&rows)?;
            let entries = if reader.reads_space_members() {
                let current = live.core.store().members().snapshot()?;
                Some(current.into_iter().map(Into::into).collect())
            } else {
                None
            };
            let rows = rows
                .into_iter()
                .map(|entry| ProviderRow::pin(&head, target.plan.header.lineage, entry))
                .collect();
            let cached = Foreign {
                space: address.space,
                head: Arc::downgrade(&head),
                program: provider.clone(),
                identity: identity.clone(),
                audience: super::super::views::members_label(live),
                expiry: nested.provider_expiry,
                exports: prepared.then_some(exports),
                rows,
                complete: nested.complete.clone(),
                policy: nested.policy.clone(),
                classes,
                members: entries,
            };
            let key = (peer.id, handle, reader.hash(), interface);
            self.notes.foreign.borrow_mut().insert(key, cached);
        }
        if !spread
            && (!prepared || queried)
            && let Err(error) = frame.project_reference(
                reader,
                site(),
                &pd,
                || provider.query_plan(Some(&identity)),
                &identity,
                labels,
                Some((
                    &mut nested.labels,
                    if external.is_some() {
                        RowOrigin::Elsewhere(handle)
                    } else {
                        RowOrigin::Here
                    },
                )),
                &mut host.world,
                &host.session,
            )
        {
            return Some(Err(error));
        }
        if let Some(members) = members {
            host.world.instance_members.insert(
                handle,
                (did(&peer.session.principal.0).as_str().into(), members),
            );
        }
        if external.is_none() {
            dependencies.append(&mut nested.dependencies);
        }
        Some(Ok(nested.provider_expiry))
    }
}

/// The most references that one read follows from other instances than its page.
/// One that leads to a kept result counts too, because its reader still takes the
/// values from that result.
const MAX_INDIRECT: usize = 16_384;

/// The most results that one read keeps for one instance.
const MAX_KEPT: usize = 256;

/// The most memory for the results that one read keeps. Each of them holds the
/// state of its instance. A result beyond this is computed again for each path.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// The levels of one read, its page included.
const MAX_LEVELS: usize = 1 + MAX_DERIVATION_HOPS;

/// The instances composed so far by this process.
#[doc(hidden)]
#[cfg(feature = "measure")]
pub static COMPOSITIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// An instance as its readers find it: its state with the values that it takes
/// from the instances it refers to. Its labels are in the dictionary of the
/// read.
struct ComposedInstance {
    /// There is none if the session cannot read the rows of the instance.
    frame: Option<Frame>,
    expiry: ProviderExpiry,
    dependencies: std::collections::BTreeSet<Space>,
    /// The estimated size of the frame.
    bytes: usize,
}

/// What the result of a composition depends on beyond the instance itself.
#[derive(Clone, Default)]
struct Reach {
    /// The instances that it was led to.
    met: std::collections::BTreeSet<Space>,
    /// The instances on the path to it that it refers to, directly or through
    /// others. Such a reference closes a cycle and has no value (XSPACE-59).
    cut: std::collections::BTreeSet<Space>,
}

/// A result that another path of the same read can use.
struct Kept<T> {
    /// The levels that were open at its instance.
    levels: usize,
    /// The levels that it opened below them, and one more where an instance was
    /// left out because none was free.
    below: usize,
    reach: Reach,
    /// Empty if the instance could not be composed.
    composed: Option<T>,
}

impl<T> Kept<T> {
    /// Whether `trail` leads to the same result. It has to leave out the same
    /// references, those that close a cycle and those that have no level left.
    fn holds(&self, trail: &Trail) -> bool {
        let complete = self.levels + self.below <= MAX_LEVELS;
        let Reach { met, cut } = &self.reach;
        (trail.total() == self.levels || complete && trail.holds(self.below))
            && cut.iter().all(|id| trail.levels.contains(id))
            && !trail.levels.iter().any(|id| met.contains(id))
    }
}

/// Results by instance, and by whether the instance was composed alone.
type KeptInstances<T> = RefCell<BTreeMap<(Space, bool), Vec<Kept<T>>>>;

/// Results whose labels are in the same dictionary.
struct Results<T> {
    by_instance: KeptInstances<T>,
    /// The size of these results.
    bytes: std::cell::Cell<usize>,
    /// The size of all results that the read keeps now.
    total: std::rc::Rc<std::cell::Cell<usize>>,
    /// Whether one did not fit. A later one can hold that one, so none is kept.
    closed: std::cell::Cell<bool>,
}

impl<T> Results<T> {
    fn new(total: std::rc::Rc<std::cell::Cell<usize>>) -> Self {
        Self {
            by_instance: Default::default(),
            bytes: Default::default(),
            total,
            closed: Default::default(),
        }
    }

    /// Counts the size of another result. Returns whether it may be kept.
    fn hold(&self, bytes: usize) -> bool {
        let total = self.total.get().saturating_add(bytes);
        if self.closed.get() || total > MAX_KEPT_BYTES {
            self.closed.set(true);
            return false;
        }
        self.total.set(total);
        self.bytes.set(self.bytes.get() + bytes);
        true
    }
}

impl<T> Drop for Results<T> {
    fn drop(&mut self) {
        self.total.set(self.total.get() - self.bytes.get());
    }
}

type Through = BTreeMap<(PlanHash, std::collections::BTreeSet<ViewId>), bool>;

/// The levels from a page or an event down to the instance being read or drawn.
/// An application of a sub-pattern repeats its instance.
///
/// Every level needs a part of the stack of the thread that evaluates
/// ([`EVALUATION_STACK_BYTES`](crate::launch::EVALUATION_STACK_BYTES)). XSPACE-59
/// ends a trail at [`MAX_DERIVATION_HOPS`] levels below its page. A level counts
/// the same whether an instance is drawn or read, here or in another space.
#[derive(Clone)]
pub(crate) struct Trail {
    /// A reference passed to a handler names the instance on the handler's branch.
    branch: Option<u64>,
    /// The levels since the last start, for the instances that close a cycle.
    levels: Vec<[u8; 32]>,
    /// The levels of the windows and spaces around these.
    above: usize,
    /// Whether it came here from another space.
    crossed: bool,
    /// The page of this session shows, reads or calls the last instance, which is
    /// not the page's own. The server then holds its session fields.
    shown: bool,
    /// Whether the reader of the last instance takes only values that do not
    /// read through a reference. The instances of this space that such an
    /// instance refers to are not composed for it. What it looks up and the
    /// instances of other spaces are.
    alone: bool,
    /// What the instances of this space have read of its root.
    pub(super) root: root::Readings,
    used: std::rc::Rc<Used>,
    /// Compositions whose labels are in the dictionary of this read.
    kept: std::rc::Rc<Results<std::rc::Rc<ComposedInstance>>>,
    /// What each composition since the last start that has not ended yet has met
    /// so far.
    reaches: std::rc::Rc<RefCell<Vec<Reach>>>,
}

/// What all paths of one read share.
#[derive(Default)]
struct Used {
    /// The instances reached through another instance.
    indirect: std::cell::Cell<usize>,
    /// The most levels that were open, and one more where an instance was left
    /// out because none was free.
    levels: std::cell::Cell<usize>,
    /// Whether the views of a plan read through a reference.
    through: RefCell<Through>,
}

impl Trail {
    /// Starts outside every instance. The first one entered is read as on its
    /// own page.
    pub fn outside() -> Self {
        Self {
            branch: None,
            levels: vec![],
            above: 0,
            crossed: false,
            shown: false,
            alone: false,
            root: Default::default(),
            used: Default::default(),
            kept: std::rc::Rc::new(Results::new(Default::default())),
            reaches: Default::default(),
        }
    }

    pub(super) fn argument(installed: &InstancePlan) -> Self {
        Self {
            branch: installed.branch.as_ref().map(|(view, _)| view.branch_id),
            ..Self::outside()
        }
    }

    /// Starts outside every instance, below this trail.
    pub fn detached(&self) -> Self {
        Self {
            above: self.total(),
            branch: self.branch,
            root: self.root.clone(),
            used: self.used.clone(),
            kept: std::rc::Rc::new(Results::new(self.kept.total.clone())),
            ..Self::outside()
        }
    }

    pub fn new(root: [u8; 32]) -> Self {
        Self {
            levels: vec![root],
            ..Self::outside()
        }
    }

    /// Starts at an instance whose verb the page calls.
    pub fn called(instance: [u8; 32]) -> Self {
        Self {
            shown: true,
            ..Self::new(instance)
        }
    }

    /// Starts at `instance` for a reader on another server, which has `above`
    /// levels open.
    pub fn under(above: usize, instance: [u8; 32]) -> Self {
        Self {
            above,
            ..Self::new(instance)
        }
    }

    /// Starts at `instance`, the last of this trail, as on its own page.
    pub fn restart(&self, instance: [u8; 32]) -> Self {
        Self {
            levels: vec![instance],
            above: self.above + self.depth(),
            branch: self.branch,
            shown: true,
            root: self.root.clone(),
            used: self.used.clone(),
            kept: std::rc::Rc::new(Results::new(self.kept.total.clone())),
            ..Self::outside()
        }
    }

    /// The levels that are open.
    fn total(&self) -> usize {
        self.above + self.levels.len()
    }

    /// The levels that are open above the last one.
    pub fn outer(&self) -> usize {
        self.total().saturating_sub(1)
    }

    /// How many more levels fit.
    pub fn room(&self) -> usize {
        MAX_LEVELS.saturating_sub(self.total())
    }

    /// Whether `below` more levels fit.
    pub fn holds(&self, below: usize) -> bool {
        below <= self.room()
    }

    /// Records that `below` more levels were open.
    pub fn reach(&self, below: usize) {
        let levels = &self.used.levels;
        levels.set(levels.get().max(self.total() + below));
    }

    /// Runs `read`, and returns with its result how many levels it opened.
    pub fn levels_of<T>(&self, read: impl FnOnce() -> T) -> (T, usize) {
        let before = self.used.levels.replace(self.total());
        let result = read();
        let below = self.used.levels.get() - self.total();
        self.used.levels.set(before);
        self.reach(below);
        (result, below)
    }

    /// The levels below the last start.
    pub fn depth(&self) -> usize {
        self.levels.len().saturating_sub(1)
    }

    /// Goes from an instance to one that it refers to or looks up. Returns `None`
    /// where that closes a cycle, or goes too deep.
    pub fn enter(&self, instance: [u8; 32]) -> Option<Self> {
        let next = self.follow(instance)?;
        self.count()?;
        Some(next)
    }

    /// Goes to an instance as [`Self::enter`] does, but does not count it.
    fn follow(&self, instance: Space) -> Option<Self> {
        if self.levels.contains(&instance) {
            self.record(|reach| {
                reach.cut.insert(instance);
            });
            return None;
        }
        let next = self.below(instance)?;
        self.record(|reach| {
            reach.met.insert(instance);
        });
        Some(next)
    }

    /// The same path for a composition whose labels are in another dictionary.
    fn apart(&self) -> Self {
        Self {
            kept: std::rc::Rc::new(Results::new(self.kept.total.clone())),
            ..self.clone()
        }
    }

    /// Changes the record of the innermost composition that has not ended yet.
    fn record(&self, change: impl FnOnce(&mut Reach)) {
        if let Some(reach) = self.reaches.borrow_mut().last_mut() {
            change(reach);
        }
    }

    /// Adds what an instance has met to the composition that asked for it.
    fn pass_on(&self, reach: &Reach) {
        self.record(|outer| {
            outer.met.extend(&reach.met);
            outer.cut.extend(&reach.cut);
        });
    }

    /// Returns the result for the instance at the end of this path, and calls
    /// `compose` if `kept` has none that holds for this path and is `usable`.
    /// Keeps the new result if it `fits`.
    fn once<T: Clone>(
        &self,
        outer: &Self,
        kept: &KeptInstances<T>,
        usable: impl Fn(&T) -> bool,
        fits: impl FnOnce(&T) -> bool,
        compose: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        outer.count()?;
        let id = *self.levels.last()?;
        let key = (id, self.alone);
        let known = kept.borrow().get(&key).and_then(|kept| {
            let mut same = kept.iter().filter(|kept| kept.holds(self));
            let kept = same.find(|kept| kept.composed.as_ref().is_none_or(&usable))?;
            Some((kept.composed.clone(), kept.reach.clone(), kept.below))
        });
        if let Some((composed, reach, below)) = known {
            self.pass_on(&reach);
            // It opens no level again, but its reader depends on them.
            self.reach(below);
            return composed;
        }
        self.reaches.borrow_mut().push(Reach::default());
        let (composed, below) = self.levels_of(compose);
        let mut reach = self.reaches.borrow_mut().pop()?;
        // A cycle that lies wholly below this instance, or that ends at it, is
        // cut in the same way on every path to it.
        let Reach { met, cut } = &mut reach;
        cut.retain(|cut| *cut != id && !met.contains(cut));
        self.pass_on(&reach);
        // Another path can read what this one had no count left for.
        if !self.full() {
            let mut kept = kept.borrow_mut();
            let kept = kept.entry(key).or_default();
            if kept.len() < MAX_KEPT && composed.as_ref().is_none_or(fits) {
                kept.push(Kept {
                    levels: self.total(),
                    below,
                    reach,
                    composed: composed.clone(),
                });
            }
        }
        composed
    }

    /// Goes to an instance of another space, where the same identifier names
    /// another instance. [`ReadNotes::follows`] ends a cycle of spaces.
    pub fn leave(&self, instance: [u8; 32]) -> Option<Self> {
        self.count()?;
        self.fits().then(|| Self {
            levels: vec![instance],
            crossed: true,
            branch: None,
            shown: true,
            root: Default::default(),
            ..self.detached()
        })
    }

    fn count(&self) -> Option<()> {
        if self.crossed || self.depth() > 0 {
            let count = self.used.indirect.get();
            self.used.indirect.set(count.saturating_add(1));
            if count >= MAX_INDIRECT {
                if count == MAX_INDIRECT {
                    crate::exec_core::diagnostics::left_out(&self.levels[0], MAX_INDIRECT);
                }
                return None;
            }
        }
        Some(())
    }

    /// Whether there is room for one more level.
    fn fits(&self) -> bool {
        self.reach(1);
        self.holds(1)
    }

    /// Whether the count has left an instance out.
    fn full(&self) -> bool {
        self.used.indirect.get() > MAX_INDIRECT
    }

    /// Goes to an application of the same instance.
    pub fn application(&self) -> Option<Self> {
        self.below(*self.levels.last()?)
    }

    fn below(&self, instance: [u8; 32]) -> Option<Self> {
        if !self.fits() {
            return None;
        }
        let mut next = self.clone();
        next.alone = false;
        next.levels.push(instance);
        next.shown = true;
        Some(next)
    }
}

/// A view may skip rows its session cannot read. A handler needs all
/// rows and reads as the person who sent the event (CALL-15).
pub(super) enum ProjectionFor<'a> {
    View(Option<&'a ReadLimit>),
    Handler(PrincipalId, Option<[u8; 32]>),
}

impl Execution<'_> {
    /// Composes an instance that the last one of `trail` refers to, once for all
    /// paths of the read that give the same result. Its readers take only the
    /// members of `contracts` from it. Returns `None` if it cannot be composed,
    /// if it closes a cycle, or if it goes too deep.
    fn referenced(
        &self,
        peer: &Peer,
        id: Space,
        (installed, provider): (&InstancePlan, &Declaration),
        contracts: &[&MinimumInterface],
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<std::rc::Rc<ComposedInstance>> {
        let mut below = trail.follow(id)?;
        let taken = |name: &ExportName| {
            contracts.iter().any(|c| {
                let queries = c.queries.values().map(|q| &q.name);
                let mut names = c.outputs.values().map(|f| &f.name).chain(queries);
                names.any(|n| name.accepts(n))
            })
        };
        let outputs = installed.plan.interface.outputs.iter();
        let views = outputs.filter(|(_, output)| taken(&output.name));
        let views: std::collections::BTreeSet<_> = views.map(|(&view, _)| view).collect();
        let mut through = trail.used.through.borrow_mut();
        let key = (installed.hash, views);
        let reads = through.entry(key).or_insert_with_key(|(_, views)| {
            // An export that a pattern takes from an instance in its input is an
            // input of its own.
            let named = provider.lock.exports.active.iter();
            let named = named.filter(|(name, _)| name.starts_with("member:"));
            let passed: std::collections::BTreeSet<_> =
                named.map(|(_, &number)| InputId(number)).collect();
            let views = views.iter().copied();
            let plan = &installed.plan;
            plan.reads_through_references(views, |input| passed.contains(input))
        });
        below.alone = !*reads;
        drop(through);
        // A frame that has read a withheld member withholds all that is read of
        // it later.
        let usable = |c: &std::rc::Rc<ComposedInstance>| {
            c.frame
                .as_ref()
                .is_some_and(|f| f.world.withheld.read().is_none())
        };
        // A lazy query owns a world outside the estimate. Clones of a world
        // share the marker set by a read of a withheld member.
        let fits = |c: &std::rc::Rc<ComposedInstance>| {
            c.frame.as_ref().is_some_and(|frame| {
                frame.world.member_queries.is_empty()
                    && frame.world.withheld.is_empty()
                    && below.kept.hold(c.bytes)
            })
        };
        below.once(trail, &below.kept.by_instance, usable, fits, || {
            let mut current = self.composed(
                peer,
                installed,
                labels,
                &below,
                ProjectionFor::View(peer.limit(self.live?).as_ref()),
            )?;
            let mut frame = current.frame(installed.hash);
            *labels = current.labels;
            let bytes = frame.as_mut().map(|frame| frame.world.projection_bytes());
            Some(std::rc::Rc::new(ComposedInstance {
                bytes: bytes.unwrap_or_default(),
                frame,
                expiry: current.provider_expiry,
                dependencies: current.dependencies,
            }))
        })
    }

    /// Projects the last instance of `trail`. The projection takes `labels`.
    /// They stay with the caller if it fails.
    pub(super) fn composed(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        labels: &mut LabelDictionary,
        trail: &Trail,
        purpose: ProjectionFor<'_>,
    ) -> Option<Projection> {
        let (actor, skip, written, limit) = match purpose {
            ProjectionFor::View(limit) => (peer.session.principal, true, None, limit),
            ProjectionFor::Handler(actor, written) => (actor, false, written, None),
        };
        #[cfg(feature = "measure")]
        COMPOSITIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut current = self.project_with(
            actor,
            Some(peer),
            *trail.levels.last()?,
            installed,
            skip,
            labels,
            None,
            limit,
        )?;
        // A mounted member has its own template on this page. A read of a
        // member's exports alone has no such view of the tab.
        let mounted = matches!(self.capture, Some(Capture::Member)) && self.member_asset.is_some();
        let restored = !trail.shown
            || (self.capture.is_some() && !mounted)
            || installed.branch.is_some()
            || self.replaying
            || self
                .add_session_fields(peer, installed, &mut current)
                .is_some();
        let composed = self.live.filter(|_| restored).and_then(|live| {
            live.attach_exports(peer, installed, written, &mut current, &trail.root, limit);
            live.compose_handles(peer, installed, skip, &mut current, trail)?;
            live.compose_absent(installed, &mut current)
        });
        if composed.is_none() {
            *labels = current.labels;
            self.notes.failed(current.dependencies);
            return None;
        }
        Some(current)
    }
}

#[test]
fn a_trail_ends_at_a_cycle_at_its_levels_and_at_its_count() {
    let trail = Trail::new([0; 32]);
    assert!(trail.enter([0; 32]).is_none());
    let next = trail.enter([1; 32]).unwrap();
    assert!(next.enter([0; 32]).is_none());
    assert!(next.application().unwrap().enter([1; 32]).is_none());

    let mut deep = trail.clone();
    for level in 1..=MAX_DERIVATION_HOPS as u8 {
        assert!(deep.holds(1));
        deep = deep.enter([level; 32]).unwrap();
    }
    assert!(!deep.holds(1));
    assert!(deep.enter([99; 32]).is_none());
    assert!(deep.application().is_none());
    assert!(deep.leave([99; 32]).is_none());

    // Instances that the page itself refers to are not counted.
    trail.used.indirect.set(MAX_INDIRECT - 1);
    assert!(next.enter([2; 32]).is_some());
    assert!(next.enter([2; 32]).is_none());
    assert!(next.restart([2; 32]).enter([3; 32]).is_some());
    let part = next.detached().enter([0; 32]).unwrap();
    assert!(part.enter([3; 32]).unwrap().enter([4; 32]).is_none());
    assert!(trail.enter([2; 32]).is_some());
}

#[test]
fn a_read_keeps_a_result_only_if_it_fits() {
    let trail = Trail::new([0; 32]);
    let kept = KeptInstances::default();
    let mut composed = 0;
    // Only the second result is kept, so the third read finds it.
    for (fits, expected) in [(false, 1), (true, 2), (true, 2)] {
        let next = trail.follow([1; 32]).unwrap();
        let compose = || {
            composed += 1;
            Some(composed)
        };
        let found = next.once(&trail, &kept, |_| true, |_| fits, compose);
        assert_eq!(found, Some(expected));
    }

    // Everything that belongs to the read counts together, for as long as it is
    // kept.
    let next = trail.restart([2; 32]);
    assert!(trail.kept.hold(MAX_KEPT_BYTES - 2));
    assert!(next.kept.hold(1));
    assert!(trail.apart().kept.hold(1));
    assert!(trail.apart().kept.hold(1));
    drop(next);
    assert!(trail.kept.hold(2));

    // What comes after a result that did not fit can hold that result.
    let next = trail.apart();
    assert!(!next.kept.hold(1));
    drop(trail);
    assert_eq!(next.kept.total.get(), 0);
    assert!(!next.kept.hold(1));
    assert!(next.apart().kept.hold(1));
}

#[test]
fn a_read_keeps_a_result_that_is_whole_at_the_last_count() {
    let trail = Trail::new([0; 32]).enter([1; 32]).unwrap();
    let kept = KeptInstances::default();
    let next = trail.follow([2; 32]).unwrap();
    for value in [2, 3] {
        trail.used.indirect.set(MAX_INDIRECT - 1);
        let found = next.once(&trail, &kept, |_| true, |_| true, || Some(value));
        assert_eq!(found, Some(2));
    }
    // A reader takes the values of a kept result, so that counts too.
    let found = next.once(&trail, &kept, |_| true, |_| true, || Some(2));
    assert_eq!(found, None);

    // Instance 3 cannot read instance 4 here, but another path may.
    let next = trail.follow([3; 32]).unwrap();
    trail.used.indirect.set(MAX_INDIRECT - 1);
    let compose = || Some(next.enter([4; 32]).map_or(0, |_| 4));
    let found = next.once(&trail, &kept, |_| true, |_| true, compose);
    assert_eq!(found, Some(0));
    assert!(!kept.borrow().contains_key(&([3; 32], false)));
}

/// Reads instance 0 of instances that refer to each other as `edges` say, with
/// `above` levels open. The text of an instance holds the texts of those it
/// refers to, with `-` for each that it has no value of. The read can follow
/// `left` more references of other instances. Returns the text with the levels
/// that the read opened, and the number of compositions.
#[cfg(test)]
fn read_text(
    edges: &[(u8, u8)],
    above: usize,
    reuse: bool,
    left: usize,
) -> ((std::rc::Rc<str>, usize), usize) {
    type Texts = KeptInstances<std::rc::Rc<str>>;
    struct Read<'a> {
        edges: &'a [(u8, u8)],
        kept: Option<Texts>,
        count: std::cell::Cell<usize>,
    }
    fn text(read: &Read, id: u8, trail: &Trail) -> std::rc::Rc<str> {
        read.count.set(read.count.get() + 1);
        let mut out = id.to_string();
        for &(_, to) in read.edges.iter().filter(|(from, _)| *from == id) {
            let inner = trail.follow([to; 32]).and_then(|next| {
                let fresh = Texts::default();
                let kept = read.kept.as_ref().unwrap_or(&fresh);
                next.once(
                    trail,
                    kept,
                    |_| true,
                    |_| true,
                    || Some(text(read, to, &next)),
                )
            });
            out += &inner.map_or("-".into(), |inner| format!("({inner})"));
        }
        out.into()
    }
    let read = Read {
        edges,
        kept: reuse.then(Texts::default),
        count: Default::default(),
    };
    let trail = Trail::under(above, [0; 32]);
    trail.used.indirect.set(MAX_INDIRECT - left);
    let found = trail.levels_of(|| text(&read, 0, &trail));
    (found, read.count.get())
}

/// Both reads follow the same references in the same order. A kept result counts
/// once and stands for all that it was read from, so a read that keeps results
/// gets further before its limit.
#[test]
fn a_read_with_kept_results_has_all_that_its_limit_leaves_without_them() {
    // Whether `most` is `least` with values in some places where that has none.
    fn extends(most: &str, least: &str) -> bool {
        let mut most = most.chars();
        least.chars().all(|expected| {
            let mut next = most.next();
            if expected == '-' && next == Some('(') {
                let mut open = 1;
                while open > 0 {
                    next = most.next();
                    match next {
                        Some('(') => open += 1,
                        Some(')') => open -= 1,
                        Some(_) => {}
                        None => return false,
                    }
                }
                return true;
            }
            next == Some(expected)
        }) && most.next().is_none()
    }
    assert!(extends("0(1(2))-", "0(1-)-"));
    assert!(!extends("0(1-)-", "0(1(2))-"));
    assert!(!extends("0(1(3))-", "0(1(2))-"));

    // Six instances that all refer to each other, and a ring of eight.
    let all = (0..6).flat_map(|from| (0..6).map(move |to| (from, to)));
    let all = all.filter(|(from, to)| from != to).collect::<Vec<_>>();
    let ring = (0..8).flat_map(|from| [1, 3, 5, 7].map(|step| (from, (from + step) % 8)));
    for edges in [all, ring.collect()] {
        let mut further = 0;
        for left in 0..320 {
            let ((kept, _), _) = read_text(&edges, 0, true, left);
            let ((fresh, _), _) = read_text(&edges, 0, false, left);
            assert!(extends(&kept, &fresh), "{left}: {kept} {fresh}");
            further += usize::from(kept != fresh);
        }
        assert!(further > 0);
    }
}

/// Fifty notes, of which each links to three others and these back. Most results
/// hold for few paths, so the read reaches its limit.
#[test]
fn a_read_of_many_links_ends_at_its_limit_with_kept_results_too() {
    struct Read {
        kept: KeptInstances<()>,
        composed: std::cell::Cell<usize>,
        followed: std::cell::Cell<usize>,
    }
    fn walk(read: &Read, id: u8, trail: &Trail) {
        read.composed.set(read.composed.get() + 1);
        for to in [1, 5, 11, 49, 45, 39].map(|step| (id + step) % 50) {
            let Some(next) = trail.follow([to; 32]) else {
                continue;
            };
            let compose = || {
                walk(read, to, &next);
                Some(())
            };
            let found = next.once(trail, &read.kept, |_| true, |_| true, compose);
            if found.is_some() {
                read.followed.set(read.followed.get() + 1);
            }
        }
    }
    let read = Read {
        kept: Default::default(),
        composed: Default::default(),
        followed: Default::default(),
    };
    walk(&read, 0, &Trail::new([0; 32]));
    // The six links of the page itself do not count.
    assert_eq!(read.followed.get(), MAX_INDIRECT + 6);
    assert!(read.composed.get() * 3 < MAX_INDIRECT);
}

#[test]
fn a_kept_composition_is_what_its_path_would_have_read() {
    // Every way in which four instances can refer to each other.
    let edges = (0..4).flat_map(|from| (0..4).map(move |to| (from, to)));
    let edges = edges.filter(|(from, to)| from != to).collect::<Vec<_>>();
    for graph in 0..1_u32 << edges.len() {
        let chosen = edges.iter().enumerate();
        let chosen = chosen.filter(|(n, _)| graph >> n & 1 == 1);
        let graph = chosen.map(|(_, &edge)| edge).collect::<Vec<_>>();
        // All levels are free, or two below the first instance.
        for above in [0, MAX_LEVELS - 3] {
            let read = |reuse| read_text(&graph, above, reuse, MAX_INDIRECT);
            let (kept, fresh) = (read(true), read(false));
            assert_eq!(kept.0, fresh.0, "{above} {graph:?}");
            assert!(kept.1 <= fresh.1);
        }
    }

    // Each instance refers to the next ones, past the last level. A cycle at
    // the end is cut in a different place for each path that enters it.
    let above = 5;
    for (count, skip, cycle) in [(16, 2, false), (14, 3, false), (14, 2, true)] {
        let mut graph = vec![];
        for from in 0..count {
            graph.extend((from + 1..=from + skip).map(|to| (from, to)));
        }
        graph.retain(|&(_, to)| to < count);
        if cycle {
            graph.extend([(count - 1, count - 4), (5, 3)]);
        }
        let read = |reuse| read_text(&graph, above, reuse, MAX_INDIRECT);
        let (kept, fresh) = (read(true), read(false));
        assert!(fresh.1 < MAX_INDIRECT, "{}", fresh.1);
        assert_eq!(kept.0, fresh.0, "{graph:?}");
        assert!(kept.1 * 2 < fresh.1, "{} of {}", kept.1, fresh.1);
    }

    // Notes that each read all later ones.
    let graph = (0..14).flat_map(|from| (from + 1..14).map(move |to| (from, to)));
    let (_, count) = read_text(&graph.collect::<Vec<_>>(), above, true, MAX_INDIRECT);
    assert!(count <= 14 * MAX_LEVELS, "{count}");
}

#[test]
fn a_trail_starts_outside_and_counts_on_in_another_space() {
    let page = Trail::outside().enter([0; 32]).unwrap();
    assert_eq!(page.depth(), 0);
    assert!(page.enter([0; 32]).is_none());

    // The other space starts its own levels, and can use the same identifiers.
    let away = page.enter([1; 32]).unwrap().leave([2; 32]).unwrap();
    assert_eq!(away.depth(), 0);
    assert!(away.enter([2; 32]).is_none());
    away.used.indirect.set(MAX_INDIRECT - 1);
    assert!(!away.full());
    assert!(away.enter([1; 32]).is_some());
    assert!(!away.full());
    assert!(away.enter([1; 32]).is_none());
    assert!(away.full());
    assert!(away.leave([3; 32]).is_none());

    // A part of the page starts outside again, with the same count.
    let part = away.detached().enter([0; 32]).unwrap();
    assert!(part.enter([1; 32]).unwrap().enter([2; 32]).is_none());
}

#[test]
fn a_trail_counts_a_window_and_a_space_as_any_other_level() {
    let read = Trail::new([0; 32]).enter([1; 32]).unwrap();
    assert_eq!(read.total(), 2);
    assert_eq!(read.restart([1; 32]).total(), 2);
    assert_eq!(read.application().unwrap().total(), 3);
    assert_eq!(read.leave([0; 32]).unwrap().total(), 3);
    assert_eq!(read.detached().enter([0; 32]).unwrap().total(), 3);
    assert_eq!(Trail::under(2, [0; 32]).total(), 3);

    let steps: [fn(&Trail, u8) -> Option<Trail>; 4] = [
        |trail, id| trail.enter([id; 32]),
        |trail, id| Some(trail.enter([id; 32])?.restart([id; 32])),
        |trail, id| trail.leave([id; 32]),
        |trail, _| trail.application(),
    ];
    for step in steps {
        let mut trail = Trail::new([0; 32]);
        for id in 1..=MAX_DERIVATION_HOPS as u8 {
            trail = step(&trail, id).unwrap();
        }
        assert!(step(&trail, 99).is_none());
    }
}

#[test]
fn a_read_reports_the_levels_that_it_opened() {
    let page = Trail::new([0; 32]);
    let open = |trail: &Trail, id| trail.leave([id; 32]).unwrap();
    let ((), below) = page.levels_of(|| {
        let ((), below) = open(&page, 1).levels_of(|| {});
        assert_eq!(below, 0);
        open(&open(&page, 2), 3);
    });
    assert_eq!(below, 2);
    assert!(page.holds(below));

    // One more level says that an instance was left out.
    let last = Trail::under(MAX_DERIVATION_HOPS, [0; 32]);
    assert_eq!(last.levels_of(|| last.enter([1; 32]).is_none()), (true, 1));
    assert!(!last.holds(1));
}

#[test]
fn a_reader_that_takes_no_referenced_value_says_nothing_about_the_next_instance() {
    let mut trail = Trail::new([0; 32]).enter([1; 32]).unwrap();
    trail.alone = true;
    let below = [
        trail.enter([2; 32]),
        trail.leave([2; 32]),
        trail.application(),
        Some(trail.restart([1; 32])),
        Some(trail.detached()),
    ];
    assert!(below.iter().flatten().all(|next| !next.alone));
    assert_eq!(below.iter().flatten().count(), 5);
}

/// Why a reader gets no value of a member. `Error` also tells it from a member that
/// its reader may not have.
fn absent(
    label: commonfabric_core_kernel::TimedLabel,
    reason: UnavailableReason,
) -> commonfabric_core_exec::Datum {
    let status = match reason {
        UnavailableReason::Syncing | UnavailableReason::Error => Value::Reason(reason),
        _ => Value::Bool(true),
    };
    commonfabric_core_exec::Datum::new(status, label)
}

/// Makes one member unavailable to its reader.
pub(crate) fn unavailable_member(
    world: &mut World,
    slot: (
        Id,
        InterfaceId,
        Option<commonfabric_core_ir::plan::ExportFieldId>,
    ),
    label: commonfabric_core_kernel::TimedLabel,
    reason: UnavailableReason,
) {
    world.member_values.remove(&slot);
    world.plain_members.remove(&slot);
    remove_windows(world, (slot.0, slot.1), slot.2);
    world.member_unavailable.insert(slot, absent(label, reason));
}

/// Makes the fields and queries unavailable that a reference takes from an
/// instance that declares them. The other members of the reference stay.
pub(crate) fn unavailable_members(
    world: &mut World,
    (id, interface): (Id, InterfaceId),
    selected: &MemberSelection,
    label: &commonfabric_core_kernel::TimedLabel,
    reason: UnavailableReason,
) {
    for &field in &selected.fields {
        unavailable_member(world, (id, interface, Some(field)), label.clone(), reason);
    }
    for &query in &selected.queries {
        unavailable_query(world, (id, interface), query, label, reason);
    }
}

/// Records a query that the reader cannot call, so a part that shares this
/// projection can tell it apart from a query that no one has asked for yet.
pub(crate) fn unavailable_query(
    world: &mut World,
    key: (Id, InterfaceId),
    query: commonfabric_core_ir::plan::ExportQueryId,
    label: &commonfabric_core_kernel::TimedLabel,
    reason: UnavailableReason,
) {
    let sources = world.member_queries.entry(key).or_default();
    let member = commonfabric_core_exec::eval::member::Member::Method(query);
    sources.insert(member, Err(absent(label.clone(), reason)));
}

/// Adds the label of the inputs that led to an instance to the label that its
/// values carry on a page.
pub(crate) fn passed_on(
    labels: &mut LabelDictionary,
    audience: &commonfabric_core_kernel::TimedLabel,
    path: Label,
) -> Result<commonfabric_core_kernel::TimedLabel, commonfabric_core_kernel::KernelFault> {
    let path = labels.intern(path)?;
    let by = labels.observed(&path)?;
    labels.passed_on(&[audience], LedBy::Data(&by))
}

pub(crate) fn unavailable_instance(
    world: &mut World,
    plan: &ExecutablePlan,
    id: Id,
    interface: InterfaceId,
    audience: commonfabric_core_kernel::TimedLabel,
    reason: UnavailableReason,
) {
    world.member_queries.remove(&(id, interface));
    world.member_arrays.retain(|_, source| !matches!(source, commonfabric_core_exec::runtime::ArraySource::Member(handle, contract, ..) if (*handle, *contract) == (id,interface)));
    let contract = &plan.interface.requires[&interface];
    for export in std::iter::once(None).chain(contract.outputs.keys().copied().map(Some)) {
        unavailable_member(world, (id, interface, export), audience.clone(), reason);
    }
    for (&query, required) in &contract.queries {
        if !matches!(
            plan.types[required.row_type.0 as usize],
            TypeDef::Row { .. }
        ) {
            unavailable_query(world, (id, interface), query, &audience, reason);
        }
    }
}

/// Says that a trail ends before an instance (XSPACE-59). The instance has the
/// reason `Error`, as any other computation that cannot finish. `Refused` would
/// say that its reader may not have it.
#[derive(Debug)]
pub(in crate::directory) struct Ended;

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("A reference closes a cycle or goes too deep")
    }
}

impl std::error::Error for Ended {}

fn ended<T>() -> Option<HostResult<T>> {
    Some(Err(Ended.into()))
}

/// A reference to an instance: the row and field that hold it, and what the reader
/// asks of the instance.
type Edge = (commonfabric_core_exec::RowKey, FieldId, InterfaceId);

/// An instance that refers to others, and how it is read.
struct Referrer<'a> {
    peer: &'a Peer,
    person: &'a crate::resolve::PathReader<'a>,
    installed: &'a InstancePlan,
    program: &'a Program,
    d: &'a Declaration<'a>,
    execution: &'a Execution<'a>,
    skip: bool,
    trail: &'a Trail,
}

/// What an instance has read of those that it refers to.
struct Composed {
    host: Frame,
    providers: BTreeMap<Id, Program>,
    exports: BTreeMap<
        (Id, InterfaceId, commonfabric_core_ir::plan::ExportFieldId),
        crate::exec_core::composition::Projection,
    >,
    counters: commonfabric_core_exec::eval::EvalCounters,
    /// The outputs that the reader asks for and an instance of the plan does not give.
    missing: BTreeMap<
        (InterfaceId, PlanHash),
        std::collections::BTreeSet<commonfabric_core_ir::plan::ExportFieldId>,
    >,
}

impl Live {
    /// A provider that fails is unavailable to its reader (VIEW-80). The next
    /// read tries it again, because the failure can belong to the host.
    fn available<T>(
        &self,
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
        projected: Option<HostResult<T>>,
    ) -> Result<T, UnavailableReason> {
        match projected {
            Some(Ok(value)) => return Ok(value),
            Some(Err(error)) if error.is::<Ended>() => return Err(UnavailableReason::Error),
            Some(Err(error)) => {
                crate::exec_core::diagnostics::provider(&*error);
                if let Some(address) = external {
                    self.notes.cuts.borrow_mut().insert(address.space);
                }
            }
            None => {}
        }
        Err(self.absence(external))
    }

    /// Projects the instances that wishes of `reader` return into its world.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn project_wished(
        &self,
        peer: &Peer,
        host: &mut Frame,
        reader: &commonfabric_core_exec::VerifiedPlan,
        handles: Handles,
        labels: &mut LabelDictionary,
        dependencies: &mut std::collections::BTreeSet<Space>,
        trail: &Trail,
    ) -> Option<ProviderExpiry> {
        let mut expires = ProviderExpiry::default();
        let mut targets = Vec::with_capacity(handles.len());
        let mut reads = BTreeMap::new();
        for (id, contracts) in handles {
            let external = self
                .reader
                .borrow_mut()
                .read(|s| s.external_instance(id))
                .ok()?
                .or_else(|| {
                    self.application.homes.external(
                        peer.session.principal,
                        Some(&peer.verified),
                        id,
                    )
                });
            if let Some(address) = external
                && self.opens(peer, address.space)
            {
                *reads.entry(address.space).or_default() += 1;
            }
            targets.push((id, contracts, external));
        }
        let mut opened = self.open_together(reads);
        for (id, contracts, external) in targets {
            dependencies.insert(*id.as_bytes());
            if let Some(address) = external {
                dependencies.insert(address.space);
            }
            for interface in contracts {
                let mut audience = labels.public();
                let projected = self.project_handle(
                    peer,
                    host,
                    reader,
                    (id, interface, &mut audience),
                    external,
                    (&mut *labels, &mut *dependencies),
                    trail,
                );
                match self.available(external, projected) {
                    Ok(expiry) => expires.include(expiry),
                    Err(reason) => {
                        let edge = (id, interface, audience);
                        let world = &mut host.world;
                        self.without_projection(world, reader, edge, external, reason);
                        self.withhold_busy(world, id, external);
                    }
                }
            }
            if let Some(address) = external {
                opened.finish(address.space);
            }
        }
        Some(expires)
    }

    /// Gives the instance `id` of `external` no values, and says why. An event
    /// that reads one while its space is closed runs once the space reopens.
    pub(super) fn without_projection(
        &self,
        world: &mut World,
        plan: &ExecutablePlan,
        (id, interface, audience): (Id, InterfaceId, commonfabric_core_kernel::TimedLabel),
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
        reason: UnavailableReason,
    ) {
        let pass = self.notes.remote.borrow();
        if let Some(address) = external
            && matches!(reason, UnavailableReason::Syncing)
            && !pass.display
            && !pass.exporting
        {
            world.withheld.instance(id, address.space);
        }
        unavailable_instance(world, plan, id, interface, audience, reason);
    }

    /// Withholds the values of an instance whose space is closed, so that an
    /// event waits only if it reads one. Returns false if the space is not
    /// closed.
    pub(super) fn withhold(
        &self,
        world: &mut World,
        plan: &ExecutablePlan,
        edge: (Id, InterfaceId, commonfabric_core_kernel::TimedLabel),
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
    ) -> bool {
        let reason = self.absence(external);
        let closed = matches!(reason, UnavailableReason::Syncing);
        if closed {
            self.without_projection(world, plan, edge, external, reason);
        }
        closed
    }

    /// Why an event cannot use the instance `target` whose address its argument
    /// gives. One in a space that is closed is there once the space reopens.
    pub(super) fn unprojected(
        &self,
        target: Option<commonfabric_core_store::instances::ExternalInstance>,
    ) -> crate::protocol::ReasonClass {
        if let Some(address) = target
            && matches!(self.absence(target), UnavailableReason::Syncing)
        {
            let mut busy = self.notes.busy_sources.borrow_mut();
            busy.insert(address.space);
            return crate::protocol::ReasonClass::Unavailable;
        }
        crate::protocol::ReasonClass::NotFound
    }

    /// Why an instance that a view could not project has no values.
    pub(super) fn absence(
        &self,
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
    ) -> UnavailableReason {
        // An instance of this space needs nothing of the directory.
        let Some(target) = external else {
            return UnavailableReason::Refused;
        };
        let Some(directory) = self.application.directory.upgrade() else {
            return UnavailableReason::Refused;
        };
        let busy = self.notes.busy_sources.borrow();
        let remote = self.notes.remote.borrow();
        remote.absence(&directory, &target, &busy)
    }

    /// Withholds an instance that could not be loaded from a request to a service
    /// if that can be because a space is in use. For an instance of this space it
    /// is one that the instance reads.
    fn withhold_busy(
        &self,
        world: &mut World,
        id: Id,
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
    ) {
        let notes = &self.notes;
        if !notes.remote.borrow().request {
            return;
        }
        let busy = notes.busy_sources.borrow();
        let space = match external {
            Some(address) => busy.get(&address.space),
            None => busy.first(),
        };
        if let Some(&space) = space {
            world.withheld.instance(id, space);
        }
    }

    /// Reads what `current` takes from the root of the space and from the
    /// instances it refers to.
    pub(super) fn compose_projection(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        skip: bool,
        mut current: Projection,
        trail: &Trail,
    ) -> Option<Projection> {
        let limit = peer.limit(self);
        self.attach_exports(
            peer,
            installed,
            None,
            &mut current,
            &trail.root,
            limit.as_ref(),
        );
        self.compose_handles(peer, installed, skip, &mut current, trail)?;
        self.compose_absent(installed, &mut current)?;
        Some(current)
    }

    /// Supplies the lists that `current` reads from instances that are absent.
    fn compose_absent(&self, installed: &InstancePlan, current: &mut Projection) -> Option<()> {
        use crate::exec_core::composition::{absent_lists, lists_absent};
        let plan = &installed.plan;
        if !lists_absent(plan) {
            return Some(());
        }
        let session = current.policy.session(&current.session, 0, &current.labels);
        let (caller, _) = session.ok()?;
        let (labels, world) = (&mut current.labels, &mut current.world);
        let absent = absent_lists(plan, caller.clearance(), labels, world).ok()?;
        current.home_inputs.extend(absent);
        Some(())
    }

    /// Reads the values that `current` takes from the instances it refers to.
    /// An instance that has no projection is unavailable to it (VIEW-80). So is
    /// the reference that closes a cycle (XSPACE-59).
    pub(super) fn compose_handles(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        skip: bool,
        current: &mut Projection,
        trail: &Trail,
    ) -> Option<()> {
        if installed.branch.is_some()
            || installed.plan.interface.requires.is_empty()
            || installed.ui.as_ref().is_some_and(Ui::configured)
        {
            return Some(());
        }
        let mut targets = BTreeMap::new();
        for key in &current.handles {
            let Some(row) = current.world.rows.get(key) else {
                continue;
            };
            for (&field, v) in &row.fields {
                let ty = installed.plan.relations[&key.relation].fields[&field].ty.ty;
                commonfabric_core_exec::instances::visit_handles(
                    &installed.plan,
                    ty,
                    v,
                    &mut |id, interface| {
                        let edges = targets.entry(id).or_insert_with(Vec::new);
                        edges.push((key.clone(), field, interface));
                    },
                )
                .ok()?;
            }
        }
        let has_wishes = installed.plan.inputs.iter().any(|(id, slot)| {
            slot.wish.is_some()
                && !current.world.inputs.contains_key(id)
                && commonfabric_core_exec::instances::contains_instance_handle(
                    &installed.plan,
                    slot.ty,
                )
        });
        if targets.is_empty() && !has_wishes {
            return Some(());
        }
        let program = if let Some(read) = &mut current.publication {
            Program::installed(
                read.imports(self, installed.hash)?,
                installed.hash,
                installed.lock.as_deref()?,
            )?
        } else {
            Program::load(self, installed)?
        };
        let d = program.declaration();
        let person = self.path_reader(peer, None);
        let mut host = current.frame(installed.hash)?;
        let mut wished = Handles::new();
        if has_wishes {
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let eval = commonfabric_core_exec::eval::Evaluator::new(
                &d.plan,
                &host.world,
                &host.session,
                &self.application.identity,
                &bindings,
                &authority,
            );
            let unbound = |id: &InputId| !host.world.inputs.contains_key(id);
            let supplied = &current.home_inputs;
            wished_handles(&eval, supplied, &mut current.labels, unbound, &mut wished).ok()?;
        }
        if targets.is_empty() && wished.is_empty() {
            current.world = host.world;
            return Some(());
        }
        let expiry = self.project_wished(
            peer,
            &mut host,
            &d.plan,
            wished,
            &mut current.labels,
            &mut current.dependencies,
            trail,
        )?;
        current.provider_expiry.include(expiry);
        let ids: Vec<_> = targets.keys().copied().collect();
        let addresses = match leased_addresses(self.core.store(), &self.application.leases, &ids) {
            Some(addresses) => addresses,
            None => self
                .reader
                .borrow_mut()
                .read(|s| s.external_instances(&ids))
                .ok()?,
        };
        let mut reads = BTreeMap::new();
        for (id, edges) in &targets {
            let Some(address) = addresses
                .get(id)
                .filter(|address| self.opens(peer, address.space))
            else {
                continue;
            };
            for (row, field, _) in edges {
                let clearance = host.session.clearance();
                if readable_field(&host.world, row, *field, clearance, &mut current.labels).ok()? {
                    *reads.entry(address.space).or_default() += 1;
                    break;
                }
            }
        }
        let mut opened = self.open_together(reads);
        let mut execution = self.execution();
        execution.capture = Some(Capture::Member);
        execution.render_positions = current.historical.as_ref().map(|render| render.positions);
        let reader = Referrer {
            peer,
            person: &person,
            installed,
            program: &program,
            d: &d,
            execution: &execution,
            skip,
            trail,
        };
        let mut members = Composed {
            host,
            providers: BTreeMap::new(),
            exports: BTreeMap::new(),
            counters: Default::default(),
            missing: BTreeMap::new(),
        };
        for (id, edges) in targets {
            // Nothing on the page may tell where a reference leads that this
            // person may not read. The page is as if the reference were empty.
            let mut followed = Vec::with_capacity(edges.len());
            for edge in edges {
                let (row, field, _) = &edge;
                let (world, labels) = (&members.host.world, &mut current.labels);
                let clearance = members.host.session.clearance();
                if readable_field(world, row, *field, clearance, labels).ok()? {
                    followed.push(edge);
                }
            }
            let edges = followed;
            if edges.is_empty() {
                continue;
            }
            current.dependencies.insert(*id.as_bytes());
            let external = addresses.get(&id).copied();
            if let Some(address) = external {
                current.dependencies.insert(address.space);
                for (_, _, interface) in edges {
                    let mut audience = current.labels.public();
                    let projected = self.project_handle(
                        peer,
                        &mut members.host,
                        &d.plan,
                        (id, interface, &mut audience),
                        external,
                        (&mut current.labels, &mut current.dependencies),
                        trail,
                    );
                    match self.available(external, projected) {
                        Ok(expiry) => current.provider_expiry.include(expiry),
                        Err(reason) => {
                            let edge = (id, interface, audience);
                            let world = &mut members.host.world;
                            // This comes before `external_arguments`, which also
                            // withholds the arguments of a withheld instance.
                            self.without_projection(world, &d.plan, edge, external, reason);
                            self.withhold_busy(world, id, external);
                        }
                    }
                    current.home_inputs.extend(
                        program
                            .external_arguments(
                                id,
                                interface,
                                &mut current.labels,
                                &mut members.host.world,
                            )
                            .ok()?,
                    );
                }
                opened.finish(address.space);
                continue;
            }
            let Some(target) = self.instance_plan(peer, *id.as_bytes(), None) else {
                for (_, _, interface) in edges {
                    let reason = UnavailableReason::Refused;
                    let public = current.labels.public();
                    unavailable_instance(
                        &mut members.host.world,
                        &d.plan,
                        id,
                        interface,
                        public,
                        reason,
                    );
                    program
                        .external_arguments(
                            id,
                            interface,
                            &mut current.labels,
                            &mut members.host.world,
                        )
                        .ok()?;
                }
                continue;
            };
            // A handle whose label does not tell of a protected instance can name
            // it too, so what is read of it carries the label of its existence.
            let existence = current.labels.intern(target.existence.clone()).ok()?;
            if installed.plan.reads_membership() {
                // instance_plan checks live access. Same-space handles display
                // the session's role and use its member snapshot at render time.
                members.host.world.instance_roles.insert(
                    id,
                    (
                        current.session.principal.as_str().into(),
                        current.reference_role(peer),
                        existence.clone(),
                    ),
                );
            }
            if edges.iter().all(|(row, field, interface)| {
                matches!(
                    *members.host.world.rows[row].fields[field].value,
                    Value::Reference(Reference::Handle(_))
                ) && d
                    .plan
                    .interface
                    .requires
                    .get(interface)
                    .is_none_or(|c| c.outputs.is_empty() && !c.has_member_queries())
            }) {
                continue;
            }
            // The role above does not count as a value read through the reference.
            if trail.alone {
                continue;
            }
            // An instance that failed while another request used a space can be
            // `busy`. Its arguments are then withheld too, so this comes before them.
            let withdraw = |edges: &[Edge], current: &mut Projection, world: &mut World, busy| {
                for (_, _, interface) in edges {
                    let known = existence.clone();
                    let reason = UnavailableReason::Error;
                    unavailable_instance(world, &d.plan, id, *interface, known, reason);
                    if busy {
                        self.withhold_busy(world, id, None);
                    }
                    program
                        .external_arguments(id, *interface, &mut current.labels, world)
                        .ok()?;
                }
                Some(())
            };
            let provider = match Program::read(self, &target) {
                Ok(provider) => provider,
                Err(reason) => {
                    self.application.unreadable(id, target.hash, reason);
                    withdraw(&edges, current, &mut members.host.world, false)?;
                    continue;
                }
            };
            let contracts = edges
                .iter()
                .map(|(_, _, i)| d.plan.interface.requires.get(i));
            let contracts = contracts.collect::<Option<Vec<_>>>()?;
            let nested = execution.referenced(
                peer,
                *id.as_bytes(),
                (&target, &provider.declaration()),
                &contracts,
                &mut current.labels,
                trail,
            );
            let Some(nested) = nested else {
                withdraw(&edges, current, &mut members.host.world, true)?;
                continue;
            };
            let read = (&target, id, &existence);
            let composed = self.compose_instance(
                &reader,
                read,
                &edges,
                provider,
                &nested,
                current,
                &mut members,
            );
            if let Err(reason) = composed {
                self.application.unreadable(id, target.hash, reason);
                members
                    .exports
                    .retain(|(instance, _, _), _| *instance != id);
                withdraw(&edges, current, &mut members.host.world, true)?;
            }
        }
        let Composed {
            mut host,
            providers,
            exports,
            ..
        } = members;
        let declarations = providers
            .iter()
            .map(|(id, p)| (*id, p.declaration()))
            .collect::<BTreeMap<_, _>>();
        for &query in d.plan.interface.listing_reads.keys() {
            if !skip
                || commonfabric_core_exec::eval::composition::map_floors(&d.plan, query).is_empty()
            {
                continue;
            }
            let (via, interface, field) =
                commonfabric_core_exec::eval::composition::listing_export(&d.plan, query)?;
            let mut audit = |q: QueryId, key: &commonfabric_core_exec::RowKey, source| {
                current.omissions.insert((q, key.clone()), source);
                Ok(())
            };
            host.listing(&d, query, via, &mut current.labels, &mut audit, |id| {
                let Some(value) = exports.get(&(id, interface, field)) else {
                    return Ok(None);
                };
                let provider = declarations.get(&value.instance);
                Ok(Some((provider.ok_or("Unknown provider")?, value)))
            })
            .ok()?;
        }
        current.home_inputs.extend(host.bound_arguments().clone());
        current.world = host.world;
        Some(())
    }

    /// Reads the members that one instance of the space gives `reader` and
    /// marks the missing members as unavailable.
    #[allow(clippy::too_many_arguments)]
    fn compose_instance(
        &self,
        reader: &Referrer<'_>,
        (target, id, existence): (&InstancePlan, Id, &commonfabric_core_kernel::TimedLabel),
        edges: &[Edge],
        provider: Program,
        nested: &ComposedInstance,
        current: &mut Projection,
        members: &mut Composed,
    ) -> HostResult<()> {
        let &Referrer {
            peer,
            person,
            installed,
            program,
            d,
            execution,
            skip,
            trail,
        } = reader;
        let Composed {
            host,
            providers,
            exports,
            counters,
            missing,
        } = members;
        let pd = provider.declaration();
        // A change of what the instance depends on can repair a failure.
        current.provider_expiry.include(nested.expiry);
        current.dependencies.extend(&nested.dependencies);
        let frame = nested.frame.as_ref();
        let frame = frame.ok_or("The session cannot read its rows")?;
        let refused = |refusal: commonfabric_core_exec::Refusal| format!("{refusal:?}");
        let owner = |name: &ExportName| {
            let passed = self.member_owner(peer, person, *id.as_bytes(), name);
            passed.map_err(|refusal| format!("{refusal:?}"))
        };
        for &(ref row, field, interface) in edges {
            let contract = d.plan.interface.requires.get(&interface);
            let contract = contract.ok_or("Unknown interface")?;
            let input = host.world.inputs.iter().find_map(|(i, (k, f))| {
                (k == row && *f == field)
                    .then(|| program.input_name(*i))
                    .flatten()
            });
            let input = match input {
                Some(name) => {
                    let mark = host.world.stored_label(row, field, &mut current.labels);
                    Some((name, mark.map_err(refused)?.ok_or("Unknown reference")?))
                }
                None => None,
            };
            if target.plan.interface.delegate.is_some() {
                // Every occurrence keeps its original identity. Group fields
                // by owner before evaluating any of their queries.
                host.world.member_queries.remove(&(id, interface));
                let mut groups = BTreeMap::new();
                for (&query, required) in &contract.queries {
                    if matches!(
                        d.plan.types[required.row_type.0 as usize],
                        TypeDef::Row { .. }
                    ) {
                        continue;
                    }
                    let passed = owner(&required.name)?;
                    current.dependencies.extend(&passed.path);
                    if let Some((owner, installed)) = passed.owner {
                        groups
                            .entry(owner)
                            .or_insert_with(|| {
                                (installed, passed.label, MemberSelection::default())
                            })
                            .2
                            .queries
                            .insert(query);
                    } else {
                        let known = passed_on(&mut current.labels, existence, passed.label)?;
                        unavailable_query(
                            &mut host.world,
                            (id, interface),
                            query,
                            &known,
                            UnavailableReason::Refused,
                        );
                    }
                }
                for (&export, required) in &contract.outputs {
                    let passed = owner(&required.name)?;
                    current.dependencies.extend(&passed.path);
                    let Some((owner, installed)) = passed.owner else {
                        let slot = (id, interface, Some(export));
                        let audience = passed_on(&mut current.labels, existence, passed.label)?;
                        host.world.member_values.remove(&slot);
                        host.world.member_unavailable.insert(
                            slot,
                            commonfabric_core_exec::Datum::new(Value::Bool(true), audience),
                        );
                        continue;
                    };
                    groups
                        .entry(owner)
                        .or_insert_with(|| (installed, passed.label, MemberSelection::default()))
                        .2
                        .fields
                        .insert(export);
                }
                let view = ExportName {
                    current: "[UI]".into(),
                    former: Default::default(),
                };
                let passed = owner(&view)?;
                current.dependencies.extend(&passed.path);
                let available = passed.owner.map(|(owner, installed)| {
                    current.dependencies.insert(owner);
                    crate::http::web_view(&installed.plan).is_some()
                });
                let audience = passed_on(&mut current.labels, existence, passed.label)?;
                Frame::project_view(&mut host.world, id, interface, &audience, available);
                for (owner, (installed, path, fields)) in groups {
                    current.dependencies.insert(owner);
                    let audience = passed_on(&mut current.labels, existence, path.clone())?;
                    // The other fields of the instance can still be read.
                    let leave = |world: &mut World| {
                        let reason = UnavailableReason::Error;
                        unavailable_members(world, (id, interface), &fields, &audience, reason);
                        self.withhold_busy(world, id, None);
                    };
                    let Some(selected) = Program::load(self, &installed) else {
                        leave(&mut host.world);
                        continue;
                    };
                    let declaration = selected.declaration();
                    let extra;
                    let owner_frame = if owner == *id.as_bytes() {
                        frame
                    } else {
                        let projection = execution.referenced(
                            peer,
                            owner,
                            (&installed, &declaration),
                            &[contract],
                            &mut current.labels,
                            trail,
                        );
                        let Some(projection) = projection else {
                            leave(&mut host.world);
                            continue;
                        };
                        extra = projection;
                        current.provider_expiry.include(extra.expiry);
                        current.dependencies.extend(&extra.dependencies);
                        let frame = extra.frame.as_ref();
                        frame.ok_or("The session cannot read a delegate")?
                    };
                    if input.is_none() && skip && !d.plan.interface.listing_reads.is_empty() {
                        for &export in &fields.fields {
                            let required = &contract.outputs[&export];
                            let shape = d.plan.field_result(required, &declaration.plan);
                            if shape.is_none() && !d.plan.copies_field(required, &declaration.plan)
                            {
                                continue;
                            }
                            let name = &required.name;
                            let Some(output) = declaration
                                .plan
                                .interface
                                .outputs
                                .values()
                                .find(|o| o.name.accepts(name))
                            else {
                                continue;
                            };
                            let key = String::from_utf16(&output.name.current.to_utf16())?;
                            if let Ok(mut value) = owner_frame.export_member(
                                &declaration,
                                &self.application.identity,
                                &mut current.labels,
                                &key,
                                shape.as_ref(),
                                counters,
                            )? {
                                value.occurrence = id;
                                let label = &mut value.datum.label;
                                let by = current.labels.observed(&audience)?;
                                *label = current.labels.passed_on(&[label], LedBy::Data(&by))?;
                                exports.insert((id, interface, export), value);
                            }
                        }
                    }
                    owner_frame.project_reference(
                        &d.plan,
                        crate::exec_core::composition::ReferenceSite {
                            selected: Some(fields),
                            handle: id,
                            interface,
                            audience: existence.clone(),
                            path,
                            access: peer.space_access(self).ok_or("No access")?,
                        },
                        &declaration,
                        || selected.query_plan(None),
                        &self.application.identity,
                        &mut current.labels,
                        None,
                        &mut host.world,
                        &host.session,
                    )?;
                    providers.insert(Id::from_bytes(owner), selected);
                }
                if let Some((input, mark)) = &input {
                    current
                        .home_inputs
                        .extend(program.declaration().input_arguments(
                            input,
                            id,
                            interface,
                            mark,
                            &mut current.labels,
                            &mut host.world,
                        )?);
                }
                if current.historical.is_some() && installed.plan.reads_membership() {
                    let shown = host.world.instance_roles.get_mut(&id);
                    shown.ok_or("Unknown role")?.1 = current.policy.viewer_role;
                }
                continue;
            }
            // Nested occurrences have no column of their own to bind.
            if (input.is_none()
                && (contract.has_member_queries() || d.plan.reads_window(interface, None)))
                || !matches!(
                    *host.world.rows[row].fields[&field].value,
                    Value::Reference(Reference::Handle(_))
                )
            {
                let site = crate::exec_core::composition::ReferenceSite {
                    selected: None,
                    handle: id,
                    interface,
                    audience: existence.clone(),
                    path: Label::default(),
                    access: peer.space_access(self).ok_or("No access")?,
                };
                frame.project_reference(
                    &d.plan,
                    site,
                    &pd,
                    || provider.query_plan(None),
                    &self.application.identity,
                    &mut current.labels,
                    None,
                    &mut host.world,
                    &host.session,
                )?;
                // project_reference installs the role it checked for access.
                // Only the audit projection needs the earlier display role.
                if current.historical.is_some() && installed.plan.reads_membership() {
                    let shown = host.world.instance_roles.get_mut(&id);
                    shown.ok_or("Unknown role")?.1 = current.policy.viewer_role;
                }
                continue;
            }
            if let Some((input, mark)) = &input {
                current.home_inputs.extend(
                    program.project_input(
                        input,
                        mark,
                        crate::exec_core::composition::ReferenceSite {
                            selected: None,
                            handle: id,
                            interface,
                            audience: existence.clone(),
                            path: Label::default(),
                            access: SpaceAccess::new(
                                current.policy.viewer_role,
                                peer.reader(self).is_some(),
                            )
                            .ok_or("No access")?
                            .with_role(current.reference_role(peer)),
                        },
                        &provider,
                        frame,
                        &self.application.identity,
                        &mut current.labels,
                        None,
                        &mut host.world,
                        &host.session,
                    )?,
                );
                continue;
            }
            let has_view = crate::http::web_view(&target.plan).is_some();
            let flag = |b| commonfabric_core_exec::Datum::new(Value::Bool(b), existence.clone());
            host.world
                .member_unavailable
                .insert((id, interface, None), flag(false));
            host.world.member_values.insert(
                (id, interface, None),
                commonfabric_core_exec::Datum::new(
                    if has_view {
                        Value::Some(flag(true))
                    } else {
                        Value::Undefined
                    },
                    existence.clone(),
                ),
            );
            // What the instance does not give, as in `project_exports`.
            let missing = missing.entry((interface, target.hash)).or_insert_with(|| {
                let fields = contract.outputs.iter();
                fields
                    .filter(|(_, required)| !d.plan.gives_field(required, &pd.plan))
                    .map(|(&export, _)| export)
                    .inspect(|&export| {
                        let export = commonfabric_core_exec::eval::member::Member::Window(export);
                        let reader = d.plan.hash();
                        crate::exec_core::diagnostics::ungiven(reader, target.hash, export)
                    })
                    .collect()
            });
            for (&export, required) in &contract.outputs {
                if missing.contains(&export) {
                    let slot = (id, interface, Some(export));
                    let reason = UnavailableReason::Error;
                    unavailable_member(&mut host.world, slot, existence.clone(), reason);
                    continue;
                }
                let Some(name) = pd.projection_name(&d.plan, required)? else {
                    let slot = (id, interface, Some(export));
                    host.world.member_values.insert(
                        slot,
                        commonfabric_core_exec::Datum::new(Value::Undefined, existence.clone()),
                    );
                    host.world.member_unavailable.insert(slot, flag(false));
                    continue;
                };
                let shape = d.plan.field_result(required, &pd.plan);
                let export_value = frame.export_member(
                    &pd,
                    &self.application.identity,
                    &mut current.labels,
                    &name,
                    shape.as_ref(),
                    counters,
                )?;
                let export_value = frame.with_rows(
                    &pd,
                    export_value,
                    &self.application.identity,
                    Some(&host.world),
                    &mut current.labels,
                )?;
                let mut value = match export_value {
                    Ok(value) => value,
                    Err(Unreadable::Refused(reason)) => {
                        let reason = current.labels.join_ids(existence, &reason)?;
                        host.world.member_unavailable.insert(
                            (id, interface, Some(export)),
                            commonfabric_core_exec::Datum::new(Value::Bool(true), reason),
                        );
                        continue;
                    }
                    Err(Unreadable::Syncing(label)) => {
                        let label = current.labels.join_ids(existence, &label)?;
                        let reason = Value::Reason(UnavailableReason::Syncing);
                        host.world.member_unavailable.insert(
                            (id, interface, Some(export)),
                            commonfabric_core_exec::Datum::new(reason, label),
                        );
                        continue;
                    }
                    Err(Unreadable::Missing(label)) => {
                        let label = current.labels.join_ids(existence, &label)?;
                        let slot = (id, interface, Some(export));
                        unavailable_member(&mut host.world, slot, label, UnavailableReason::Error);
                        continue;
                    }
                    Err(Unreadable::Withheld(source)) => {
                        let slot = (id, interface, Some(export));
                        host.world.member_values.remove(&slot);
                        host.world.withheld.member(slot, source);
                        continue;
                    }
                };
                let label = &mut value.datum.label;
                let by = current.labels.observed(existence)?;
                *label = current.labels.passed_on(&[label], LedBy::Data(&by))?;
                commonfabric_core_exec::eval::member::receive(
                    &mut host.world,
                    &host.session,
                    id,
                    std::mem::take(&mut value.rows),
                    &mut current.labels,
                )
                .map_err(refused)?;
                match host.project(d, row, field, &pd, &value, &mut current.labels) {
                    Ok(true) => {
                        exports.insert((id, interface, export), value);
                    }
                    Ok(false) => {}
                    Err(_)
                        if required.ty.optional
                            || matches!(
                                d.plan.types[required.ty.ty.0 as usize],
                                TypeDef::Optional { .. }
                            ) =>
                    {
                        let slot = (id, interface, Some(export));
                        let reason = UnavailableReason::Error;
                        unavailable_member(&mut host.world, slot, existence.clone(), reason);
                    }
                    // The other values of the instance can still be read.
                    Err(_) => {
                        let slot = (id, interface, Some(export));
                        let failed = commonfabric_core_exec::Datum::new(
                            Value::Bool(true),
                            value.datum.label,
                        );
                        host.world.member_values.remove(&slot);
                        host.world.member_unavailable.insert(slot, failed);
                    }
                }
            }
        }
        providers.insert(id, provider);
        Ok(())
    }
}

use commonfabric_core_exec::runtime::{Change, Staged};
use commonfabric_core_store::{
    binding::{self, Writer},
    events::PrincipalId,
    instances::{Instance, InstanceSource, Labeled},
    space::AdminChange,
};

type PersonalColumn = (LineageId, SiteId, Id, Labeled);

pub(super) struct PartText {
    pub field: commonfabric_core_store::sequencer::text::Field,
    pub plan: Arc<crate::plans::verified::PlanAsset>,
    pub row: binding::Row,
}

#[derive(Default)]
pub(super) struct Effects {
    pub space_changes: Vec<(PlanHash, commonfabric_core_store::space::HandlerChange)>,
    /// Who signed for the person, if no session takes part in the commit.
    pub writer: Option<commonfabric_core_store::space::Provenance>,
    /// Who created `children` for the person, if no session takes part.
    pub creator_delegate: Option<PrincipalId>,
    /// Scans that continue a chain across a call or an agent's answer.
    pub continuations: Vec<(u64, Vec<u8>)>,
    pub issue_result: Option<(
        Option<commonfabric_core_store::schema::Value>,
        commonfabric_core_kernel::FactoredLabel,
    )>,
    pub external: BTreeMap<Id, commonfabric_core_store::instances::ExternalInstance>,
    pub basis: Vec<commonfabric_core_store::log::RemoteBasisEntry>,
    pub removed_owners: Vec<Id>,
    pub staged_labels: Vec<commonfabric_core_kernel::FactoredLabel>,
    /// What the event leaves in the session of its caller.
    pub session: SessionValues,
    /// What the calls of a tab's event changed in it.
    pub called: Vec<Called>,
    pub children: Vec<Child>,
    /// Initial rows that a called verb replaced or removed in the same event.
    pub changed_seeds: std::collections::BTreeSet<(RelationKey, [u8; 32])>,
    /// A browser edit has one permanent target and one checked value class.
    pub editor: Option<(Staged, commonfabric_core_store::sequencer::text::Field, u32)>,
    pub edits: Vec<commonfabric_core_exec::runtime::collaborative::durable::Write>,
    pub part_text: Vec<PartText>,
    /// Full operation and value labels for the comparison of independent loads.
    pub edit_labels: Vec<commonfabric_core_kernel::FactoredLabel>,
    pub patterns: Vec<(LineageId, pattern::Configuration)>,
    /// The instances whose verbs this event calls, with their plans.
    pub destinations: Vec<([u8; 32], InstancePlan)>,
    /// The other instances whose lists this event changes, with their plans.
    pub lenders: Vec<([u8; 32], InstancePlan)>,
    /// The plans of the instances that own the lent lists which this event changes.
    pub list_owners:
        BTreeMap<LineageId, (std::sync::Arc<crate::plans::verified::PlanAsset>, PlanHash)>,
    /// How many requests the event makes for a person, by the limit that they
    /// count against.
    pub asked: BTreeMap<
        (
            crate::connectors::Counted,
            commonfabric_core_exec::roles::Payer,
        ),
        u32,
    >,
    /// Calls in handler order, before the host supplies the event and signer.
    pub calls: Vec<super::event::calls::Outgoing>,
    pub dispatch: Option<super::event::calls::Dispatch>,
    pub received: bool,
    /// The call whose outcome this event's batch records.
    pub settles: Option<super::event::calls::Settled>,
    /// The first free position of each relation the event appended to and
    /// did not load, by the owner of its rows.
    pub positions: Vec<((RelationKey, [u8; 32]), u64)>,
    /// The former places of the stored rows that the event removes or moves.
    pub left: BTreeMap<RowKey, super::Place>,
    /// The instance that owns a list pays for its personal fields.
    flags: BTreeMap<[u8; 32], Vec<PersonalColumn>>,
    pub shared_state: Vec<PersonalColumn>,
    pub parts: Vec<(Id, SiteId, LineageId, [u8; 32], LineageId)>,
}

/// What the calls of an event changed in its tab for one called instance.
#[derive(Debug, PartialEq)]
pub(super) struct Called {
    pub instance: [u8; 32],
    pub plan: PlanHash,
    pub changes: client::TabChanges,
}

/// A checked creation staged for the parent invocation's transaction.
#[derive(PartialEq, Eq)]
pub struct Child {
    label: u32,
    plan: ExecutablePlan,
    instance: Instance,
    pub(super) bindings: BTreeMap<InputId, Binding>,
    /// The first rows of the instance's own lists, by permanent column ID.
    /// Every value in them is public.
    rows: BTreeMap<RelationId, Vec<BTreeMap<u32, commonfabric_core_store::schema::Value>>>,
    /// The path of each relation in the source, for the log.
    paths: BTreeMap<RelationId, String>,
    /// The place of each bound value that keeps readers (LABEL-130).
    places: BTreeMap<InputId, FieldUse>,
}

#[test]
fn same_changes_compares_the_deadlines_of_text_labels_across_dictionaries() {
    use commonfabric_core_kernel::Atom;

    let effects = |deadline| {
        let mut labels = LabelDictionary::new();
        let id = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::Expires(deadline)]],
                ..Default::default()
            })
            .unwrap();
        Effects {
            edit_labels: vec![labels.resolve(&id).unwrap().clone()],
            ..Default::default()
        }
    };
    assert!(effects(30).same_changes(&effects(30)));
    assert!(!effects(30).same_changes(&effects(60)));
}

#[test]
fn same_changes_compares_the_former_places_of_rows() {
    let relation = RelationKey {
        lineage: LineageId([1; 32]),
        relation: RelationId(1),
    };
    let effects = |at| Effects {
        left: [((relation, [2; 32]), ([3; 32], Some(at)))].into(),
        ..Default::default()
    };
    assert!(effects(4).same_changes(&effects(4)));
    assert!(!effects(4).same_changes(&effects(5)));
    assert!(!effects(4).same_changes(&Effects::default()));
}

impl Effects {
    /// Append hints belong only to the selective loader. Every committed
    /// change, including edits outside the row overlay, must agree.
    pub(super) fn same_changes(&self, other: &Self) -> bool {
        fn plans(
            instances: &[([u8; 32], InstancePlan)],
        ) -> impl Iterator<Item = ([u8; 32], PlanHash)> {
            instances.iter().map(|(id, plan)| (*id, plan.hash))
        }
        fn owners(effects: &Effects) -> impl Iterator<Item = (LineageId, PlanHash)> {
            let owners = effects.list_owners.iter();
            owners.map(|(&lineage, (_, hash))| (lineage, *hash))
        }
        // The two reads intern labels in separate dictionaries. Compare
        // the edit and its permanent target here and the resolved labels
        // in edit_labels, just as for edits made by a handler.
        let editor = |effects: &Self| {
            effects.editor.as_ref().map(|(entry, field, class)| {
                let Change::Set(_, _, value) = &entry.change else {
                    unreachable!("An editor sets one field")
                };
                (*field, *class, entry.text.clone(), value.value.clone())
            })
        };
        self.space_changes == other.space_changes
            && self.left == other.left
            && self.removed_owners == other.removed_owners
            && self.staged_labels == other.staged_labels
            && self.session == other.session
            && self.called == other.called
            && self.children == other.children
            && self.changed_seeds == other.changed_seeds
            && editor(self) == editor(other)
            && self.edits == other.edits
            && self.part_text.len() == other.part_text.len()
            && self.part_text.iter().zip(&other.part_text).all(|(a, b)| {
                a.field == b.field
                    && a.row == b.row
                    && a.plan.verified().hash() == b.plan.verified().hash()
            })
            && self.edit_labels == other.edit_labels
            && self.patterns == other.patterns
            && self.flags == other.flags
            && self.parts == other.parts
            && self.shared_state == other.shared_state
            && self.calls == other.calls
            && plans(&self.destinations).eq(plans(&other.destinations))
            && plans(&self.lenders).eq(plans(&other.lenders))
            && owners(self).eq(owners(other))
    }

    /// The instances beside the event's own that it changes.
    pub(super) fn others(&self) -> impl Iterator<Item = &([u8; 32], InstancePlan)> {
        self.destinations.iter().chain(&self.lenders)
    }

    /// The instances that this event creates, with their plans.
    pub(super) fn created(&self) -> impl Iterator<Item = ([u8; 32], (&ExecutablePlan, PlanHash))> {
        self.children.iter().map(|child| {
            let id = *child.instance.id.as_bytes();
            (id, (&child.plan, child.instance.plan))
        })
    }

    /// The values that [`Self::commit`] stores outside the row overlay.
    pub(super) fn owned_values(
        &self,
    ) -> impl Iterator<Item = &commonfabric_core_store::schema::Value> {
        let arguments = self
            .children
            .iter()
            .flat_map(|child| child.bindings.values())
            .filter_map(|binding| match &binding.source {
                Source::Value(value) => Some(&value.value),
                _ => None,
            });
        self.flags
            .values()
            .flatten()
            .chain(&self.shared_state)
            .map(|(.., value)| &value.value)
            .chain(arguments)
    }

    pub(super) fn changes_personal_state(&self) -> bool {
        !self.flags.is_empty() || !self.shared_state.is_empty()
    }

    pub(super) fn commit(
        &self,
        writer: &Writer<'_>,
        ingress: u64,
        actor: PrincipalId,
        delegate: Option<PrincipalId>,
    ) -> binding::Result<Option<super::event::calls::Sent>> {
        if self.dispatch.is_none()
            && self.space_changes.is_empty()
            && self.external.is_empty()
            && !self.changes_personal_state()
            && self.part_text.is_empty()
            && self.parts.is_empty()
            && self.removed_owners.is_empty()
            && self.children.is_empty()
            && self.patterns.is_empty()
            && self.continuations.is_empty()
        {
            return Ok(None);
        }
        let Some(batch) = writer.applied_batch(ingress, actor)? else {
            return Ok(None);
        };
        let sent = self
            .dispatch
            .as_ref()
            .map(|calls| calls.commit(writer))
            .transpose()?;
        for (ingress, scan) in &self.continuations {
            writer.keep_scan(*ingress, scan)?;
        }
        writer.apply_membership(actor, batch, &self.space_changes)?;
        for &target in self.external.values() {
            writer.bind_external_instance(target)?;
        }
        for &owner in &self.removed_owners {
            writer.remove_owned(owner)?;
        }
        for (lineage, pattern) in &self.patterns {
            pattern.save(writer, *lineage)?;
        }
        for part in &self.part_text {
            writer.own_text(Id::from_bytes(part.row.owner), part.field)?;
        }
        for &(owner, site, page, instance, child) in &self.parts {
            writer.record_part(owner, site, page, instance, child)?;
        }
        for (lineage, site, owner, value) in &self.shared_state {
            let key = StateKey {
                lineage: *lineage,
                site: *site,
                partition: &[0],
            };
            writer.handle_state(key, *owner, value, |_, _| Ok(value.clone()))?;
        }
        for (lineage, site, owner, value) in self.flags.values().flatten() {
            let key = StateKey {
                lineage: *lineage,
                site: *site,
                partition: &actor.0,
            };
            writer.handle_state(key, *owner, value, |_, _| Ok(value.clone()))?;
        }
        let mut installed = std::collections::BTreeSet::new();
        for child in &self.children {
            if installed.insert(child.instance.plan) {
                writer.install_child(&child.plan)?;
            }
            child.install(writer, batch, actor, delegate)?;
        }
        Ok(sent)
    }
}

/// Accepts only the linked declaration at this verified creation site.
/// A collection argument must be one of the source's actual bound inputs.
/// `class` returns the number of a label's class, or `None` where the event
/// cannot store that label.
pub(super) fn child(
    live: &Live,
    installed: &InstancePlan,
    parent: [u8; 32],
    entry: &Staged,
    world: &World,
    labels: &LabelDictionary,
    class: impl Fn(&commonfabric_core_kernel::TimedLabel) -> Option<u32>,
) -> HostResult<Child> {
    let source = Program::load(live, installed).ok_or("Missing source")?;
    let commonfabric_core_exec::runtime::Destination::Instance(site) = entry.destination else {
        return Err("Missing creation site".into());
    };
    let d = source.declaration();
    let SubPlanTarget::Plan { hash } = d.plan.sub_plans.get(&site).ok_or("Missing site")?.target
    else {
        return Err("Dynamic target".into());
    };
    let plan = source
        .assets
        .entries
        .get(&hash)
        .ok_or("Missing child")?
        .installed
        .verified();
    let name =
        declaration_name(plan.executable(), &source.lock).ok_or("Missing child declaration")?;
    let provider = Declaration {
        plan,
        lock: &source.lock,
        name,
    };
    let identity = live.core.store().space_identity()?;
    Child::linked(
        &d, &provider, parent, entry, world, &identity, labels, class,
    )
    .map(|(child, _)| child)
}

fn paths(declaration: &Declaration) -> BTreeMap<RelationId, String> {
    let paths = declaration.lock.relations.active.iter();
    paths
        .map(|(path, &id)| (RelationId(id), path))
        .filter(|(id, _)| declaration.plan.relations.contains_key(id))
        .map(|(id, path)| (id, path.clone()))
        .collect()
}

/// The places of the bound values that belong to whoever stores them.
fn places(
    declaration: &Declaration,
    bindings: &BTreeMap<InputId, Binding>,
) -> HostResult<BTreeMap<InputId, FieldUse>> {
    let plan = declaration.plan.executable();
    let mut policies = plan.policies.values();
    if !policies.any(|policy| policy.confidentiality.names_actor()) {
        return Ok(BTreeMap::new());
    }
    let mut places =
        super::input_columns(plan, declaration.lock, bindings).ok_or("Unknown child input")?;
    places.retain(|input, place| {
        let mut readers = plan.stored_readers(place.relation, Some(place.field));
        bindings.contains_key(input) && readers.next().is_some()
    });
    Ok(places)
}

impl Child {
    /// Checks a static creation and builds its durable bindings and initial state.
    #[allow(clippy::too_many_arguments)]
    pub fn linked(
        caller: &Declaration,
        provider: &Declaration,
        parent: [u8; 32],
        entry: &Staged,
        world: &World,
        identity: &commonfabric_core_ir::identity::SpaceIdentity,
        labels: &LabelDictionary,
        class: impl Fn(&commonfabric_core_kernel::TimedLabel) -> Option<u32>,
    ) -> HostResult<(Self, crate::exec_core::composition::State)> {
        if !entry.bound_verbs.is_empty() {
            return Err("Creation requires captured endpoints".into());
        }
        let hash = provider.plan.hash();
        let Change::CreateInstance { target, instance } = &entry.change else {
            return Err("Missing creation".into());
        };
        let (
            Value::Reference(Reference::Pattern { bindings, .. }),
            Value::Reference(Reference::Handle(id)),
        ) = (&*target.value, &*instance.value)
        else {
            return Err("Invalid creation".into());
        };
        if [&entry.label, &target.label, &instance.label]
            .iter()
            .any(|l| **l != labels.public())
        {
            return Err("Protected creation requires a labeled instance".into());
        }
        let mut values = BTreeMap::new();
        for (&input, (row, field)) in &world.inputs {
            if !matches!(
                caller.plan.types[caller.plan.inputs[&input].ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Writable { .. } | RefKind::Collection { .. }
                }
            ) && let Some(v) = world.rows.get(row).and_then(|r| r.fields.get(field))
            {
                values.insert(input, v.clone());
            }
        }
        let state = crate::exec_core::composition::State::new(
            caller,
            Id::from_bytes(parent),
            values,
            labels,
        )?;
        let child = state.instantiate(caller, provider, entry, identity, labels)?;
        let (bindings, lists) =
            crate::exec_core::composition::first_rows(&provider.plan, bindings, labels)?;
        let mut rows = BTreeMap::new();
        for (relation, items) in lists {
            let columns = &provider.plan.relations[&relation].fields;
            let mut encoded = Vec::with_capacity(items.len());
            for item in items {
                let mut row = BTreeMap::new();
                for (field, v) in &item {
                    if !matches!(*v.value, Value::Undefined) {
                        let stored = client::encode_field(&provider.plan, columns[field].ty.ty, v)
                            .map_err(|_| "Invalid first row")?;
                        row.insert(field.0, stored);
                    }
                }
                encoded.push(row);
            }
            rows.insert(relation, encoded);
        }
        let mut inputs = BTreeMap::new();
        for (&input, v) in &bindings {
            if matches!(*v.value, Value::Undefined) {
                // An absent value has no stored form that could keep a label.
                if !labels.is_public(&v.label) {
                    return Err("Protected creation requires a labeled instance".into());
                }
                continue;
            }
            let ty = provider.plan.inputs[&input].ty;
            let label = class(&v.label).ok_or("Unknown child label")?;
            let source = match provider.plan.types[ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                } if label == 0 => Source::Instance(InstanceSource {
                    instance: parent,
                    consumer: hash.0,
                    provider: caller.plan.hash().0,
                    interface: row_type.0,
                    input: input.0,
                    label,
                }),
                TypeDef::Reference { .. } => return Err("Unresolved binding".into()),
                _ => Source::Value(Labeled {
                    value: client::encode_field(&provider.plan, ty, v)
                        .map_err(|_| "Invalid child argument")?,
                    label,
                }),
            };
            inputs.insert(
                input,
                Binding {
                    source,
                    fields: Default::default(),
                    allow_skip: false,
                },
            );
        }
        Ok((
            Child {
                label: 0,
                instance: Instance {
                    id: *id,
                    owner: None,
                    lineage: provider.plan.header.lineage,
                    plan: hash,
                },
                plan: provider.plan.executable().clone(),
                places: places(provider, &inputs)?,
                bindings: inputs,
                rows,
                paths: paths(provider),
            },
            child,
        ))
    }

    /// Records a local creation only if the sequencer applied its parent event.
    pub fn commit(
        &self,
        writer: &Writer<'_>,
        ingress: u64,
        actor: PrincipalId,
    ) -> binding::Result<()> {
        if let Some(batch) = writer.applied_batch(ingress, actor)? {
            writer.install_child(&self.plan)?;
            self.install(writer, batch, actor, None)?;
        }
        Ok(())
    }

    /// Records the instance. Its plan is installed already.
    fn install(
        &self,
        writer: &Writer<'_>,
        batch: u64,
        actor: PrincipalId,
        delegate: Option<PrincipalId>,
    ) -> binding::Result<()> {
        if !self.plan.interface.collection_defaults.is_empty() {
            return Err(binding::Error::Format(
                "Starting rows require a top-level instance",
            ));
        }
        writer.create_linked(self.instance, &self.bindings)?;
        if self.label != 0 {
            writer.label_instance(self.instance.id, self.label)?;
        }
        writer.record_admin(
            batch,
            actor,
            AdminChange::Instantiate {
                id: *self.instance.id.as_bytes(),
                lineage: self.instance.lineage.0,
                root: false,
                delegate,
            },
        )?;
        Ok(())
    }

    /// Whether the space can hold the new instance. A save gives the tables of a
    /// created pattern the fields of the new version (LIFE-15). They keep an
    /// earlier type if instances that cannot take that version use them.
    pub(super) fn fits(
        &self,
        store: &Store,
        reported: &mut std::collections::BTreeSet<PlanHash>,
    ) -> binding::Result<bool> {
        let unfit = store.unfit_tables(&self.plan)?;
        if unfit.is_empty() {
            return Ok(true);
        }
        if reported.insert(self.instance.plan) {
            // An author names the modules and the lists.
            const PATH: usize = 200;
            let lists = unfit.into_iter().map(|relation| {
                let path = self.paths.get(&relation).map_or("", String::as_str);
                let path = path.chars().take(PATH).collect::<String>();
                format!("{path} (relation {})", relation.0)
            });
            crate::auth::log_error(
                "Refused a new instance",
                format!(
                    "The space holds tables of another version of its pattern, with other fields \
                     in {}",
                    lists.collect::<Vec<_>>().join(", ")
                ),
            );
        }
        Ok(false)
    }

    /// Registers the child’s tables and input labels before the sequencer
    /// opens its transaction. It fails for a child that does not fit. If the
    /// commit is then refused, the tables stay behind empty, and a later
    /// creation uses them. A label class that stays behind has no row, and the
    /// next equal label takes its number.
    /// Returns the first rows of its lists for the creating event to write,
    /// so that the event's limits, history and indexes cover them, or why the
    /// instance cannot have these inputs.
    pub fn prepare(
        &mut self,
        store: &mut Store,
        actor: PrincipalId,
    ) -> binding::Result<Result<Vec<(RelationKey, binding::Row)>, crate::protocol::ReasonClass>>
    {
        let lineage = self.instance.lineage;
        let stored = store.read(|s| Ok(s.relations()))?;
        if self.plan.relations.iter().any(|(&relation, def)| {
            def.scope != Scope::PerSession && !stored.contains(&RelationKey { lineage, relation })
        }) {
            store.write(|writer| writer.install_child(&self.plan))?;
        }
        use commonfabric_core_exec::space_instance::AdminError;
        let prepared =
            inputs::keep_readers(store, &self.plan, &self.places, &mut self.bindings, actor)
                .and_then(|()| {
                    let inputs = inputs::Inputs::owned(self.bindings.clone(), self.rows.clone());
                    inputs.prepare(store, self.instance, &self.plan, actor)
                });
        match prepared {
            Ok(state) => Ok(Ok(state.rows)),
            Err(AdminError::Refused(class)) => Ok(Err(class)),
            Err(AdminError::Store(error)) => Err(error),
            Err(_) => Err(binding::Error::Format("Child labels")),
        }
    }

    /// Gives `state`, the new instance, the labels that `prepare` stored with
    /// its bound values.
    pub fn labeled(
        &self,
        state: crate::exec_core::composition::State,
        classes: &commonfabric_core_store::labels::LabelStore,
        labels: &mut LabelDictionary,
    ) -> HostResult<crate::exec_core::composition::State> {
        let mut stored = BTreeMap::new();
        for &input in self.places.keys() {
            if let Source::Value(value) = &self.bindings[&input].source {
                let shape = classes.class_shape(value.label);
                let label = labels.intern(shape.ok_or("Unknown child label")?.clone())?;
                stored.insert(input, label);
            }
        }
        Ok(state.with_stored_labels(stored))
    }

    pub(super) fn id(&self) -> Id {
        self.instance.id
    }

    /// Resolves the verified executable and the existence label of a staged instance.
    pub(super) fn installed(
        &self,
        live: &Live,
        peer: &Peer,
        classes: &LabelStore,
        staged: &[commonfabric_core_kernel::FactoredLabel],
    ) -> Option<InstancePlan> {
        let hash = self.instance.plan;
        let assets = live.application.assets(live.core.store(), hash).ok()?;
        let plan = assets.entries.get(&hash)?.clone();
        let shape = classes.class_shape(self.label).or_else(|| {
            let first = classes.next_class(0).ok()?;
            staged.get(self.label.checked_sub(first)? as usize)
        })?;
        if !live.admits(
            peer,
            peer.access(live).is_some(),
            shape,
            classes,
            peer.reader(live),
        ) {
            return None;
        }
        Some(InstancePlan {
            existence: bindings::portable(shape)?,
            ui: None,
            hash,
            plan,
            lock: live.core.instance_lock(self.instance.lineage, hash).ok()?,
            branch: None,
        })
    }

    /// Supplies the projection with the values of the creation. Class numbers
    /// allocated on this snapshot belong only to the read. The event numbers
    /// each label it writes in its own dictionary.
    pub(super) fn initial(
        &self,
        live: &Live,
        actor: PrincipalId,
        classes: &mut LabelStore,
        staged: &[commonfabric_core_kernel::FactoredLabel],
        rows: &mut Vec<client::ConfirmedRow>,
    ) -> Option<BTreeMap<InputId, Binding>> {
        for label in staged {
            classes.stage_class(label).ok()?;
        }
        let mut bindings = self.bindings.clone();
        inputs::bind_readers(
            &self.plan,
            &self.places,
            &mut bindings,
            actor,
            classes,
            |classes, label| classes.stage_class(label).map_err(Into::into),
        )
        .ok()?;
        // DATA-32 admits first rows only in public lists with public fields.
        for (&relation, seeds) in &self.rows {
            if seeds.is_empty() {
                continue;
            }
            let indexes = binding::Snapshot::creation_indexes(&self.plan, relation).ok()?;
            for (index, values) in seeds.iter().enumerate() {
                let row = commonfabric_core_exec::space_instance::initial_occurrence(
                    &live.application.identity,
                    self.instance,
                    relation,
                    index as u64,
                    values.clone(),
                    &indexes,
                    0,
                );
                rows.push(client::ConfirmedRow {
                    relation,
                    row: row.into(),
                });
            }
        }
        Some(bindings)
    }

    /// Whether the creation writes rows that the whole space can read.
    pub(super) fn has_rows(&self) -> bool {
        self.rows.values().any(|rows| !rows.is_empty())
    }
}

use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_store::instances::StateKey;

impl Effects {
    /// Writes that spend the person's allowance in this instance.
    pub(super) fn personal_columns(&self, instance: [u8; 32]) -> &[PersonalColumn] {
        self.flags.get(&instance).map_or(&[], Vec::as_slice)
    }

    pub(super) fn personal_state(&mut self, instance: [u8; 32], value: PersonalColumn) {
        self.flags.entry(instance).or_default().push(value);
    }

    pub(super) fn flag(
        &mut self,
        instance: [u8; 32],
        plan: &ExecutablePlan,
        key: &commonfabric_core_exec::RowKey,
        column: &FieldUse,
        value: Labeled,
    ) {
        self.flags.entry(instance).or_default().push((
            plan.header.lineage,
            flag_key(plan, column),
            key.id,
            value,
        ))
    }
}

/// Resolve the configured declaration at the same snapshot that selected the
/// picker entry. The new statement must already exist in the staged world.
#[allow(clippy::too_many_arguments)]
pub(super) fn capture(
    live: &Live,
    peer: &Peer,
    installed: &InstancePlan,
    entry: &Staged,
    frame: &Frame,
    origins: &pattern::Origins,
    labels: &mut LabelDictionary,
    class: impl Fn(&commonfabric_core_kernel::FactoredLabel) -> Option<u32>,
) -> Result<Child, pattern::CaptureError> {
    use pattern::CaptureError;
    let Change::CreateInstance { target, instance } = &entry.change else {
        return Err(CaptureError::fault("Missing application"));
    };
    let Value::Reference(Reference::Pattern { use_id, bindings }) = &*target.value else {
        return Err(CaptureError::fault("Missing configuration"));
    };
    let commonfabric_core_exec::runtime::Destination::Instance(site) = entry.destination else {
        return Err(CaptureError::fault("Missing creation site"));
    };
    let site = installed
        .plan
        .sub_plans
        .get(&site)
        .ok_or_else(|| CaptureError::fault("Missing site"))?;
    let SubPlanTarget::Reference { interface } = site.target else {
        return Err(CaptureError::fault("Static target"));
    };
    // The creator supplies the inputs of its contract. The reference has the others.
    let supplied = &installed.plan.interface.requires[&interface].inputs;
    let bound = bindings.iter().map(|(&input, v)| (input, v.clone()));
    let bound = bound.filter(|(input, _)| !supplied.contains_key(&ExportFieldId(input.0)));
    let own = (&**installed.plan, frame.instance);
    let origin = origins.find(*use_id, &bound.collect(), own);
    let origin = origin.ok_or(CaptureError::Invalid)?;
    let host = Program::read(live, installed).map_err(CaptureError::fault)?;
    let mut patterns = pattern::Patterns::default();
    let child = patterns.resolve(live, peer, &origin)?;
    let child = child.declaration();
    let mut endpoints = BTreeMap::new();
    for (&input, v) in bindings {
        let v = match &*v.value {
            Value::Some(inner) => inner,
            _ => v,
        };
        let Value::Reference(Reference::Handle(id)) = *v.value else {
            continue;
        };
        if entry.bound_verbs.contains_key(&id) {
            continue;
        }
        // `resolve` has checked the instances that the reference itself binds.
        if !origin.bindings.contains_key(&input) {
            patterns.fits(live, peer, &child, input, v)?;
        }
        let provider = live.instance_plan(peer, *id.as_bytes(), None);
        endpoints.insert(id, provider.ok_or(CaptureError::Gone)?.hash);
    }
    let class = |shape: &_| -> HostResult<u32> {
        class(shape).ok_or_else(|| "Missing capture label".into())
    };
    if target.label != entry.label || instance.label != entry.label {
        return Err(CaptureError::fault("Inconsistent instance label"));
    }
    let captured = frame.capture(
        &host.declaration(),
        &child,
        entry,
        &endpoints,
        labels,
        class,
    )?;
    Ok(Child {
        label: class(
            labels
                .resolve(&instance.label)
                .map_err(CaptureError::fault)?,
        )
        .map_err(CaptureError::fault)?,
        plan: child.plan.executable().clone(),
        instance: captured.instance,
        places: places(&child, &captured.inputs).map_err(pattern::CaptureError::Fault)?,
        bindings: captured.inputs,
        rows: Default::default(),
        paths: paths(&child),
    })
}

#[test]
fn the_log_names_the_list_that_an_instance_cannot_store() -> HostResult<()> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };

    let compile = |rows: &str, view: &str, lock: Option<PlanLock>| {
        let source = format!(
            r#"import {{ type Default, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
interface State {{ title: Default<string, "">; lines: Default<{{ {rows} }}[], []>; }}
export const Note = pattern((s: PatternState<State>) => ({{
  [UI]: <p>{{s.title}}{{{view}.map((line) => <i>{{line.text}}</i>)}}</p>,
}}));"#
        );
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source)].into(),
            lock_mode: match lock {
                Some(_) => LockMode::Update,
                None => LockMode::Init,
            },
            lock,
            edits: Default::default(),
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!("{:?}", request.modules)
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
        (plan, compiled.updated_lock)
    };
    let ranked = "text: string; rank: Default<number, 0>";
    let (first, lock) = compile(ranked, "s.lines", None);
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("space"))?;
    store.install_plan(&first)?;
    let sorted = "s.lines.toSorted((a, b) => b.rank - a.rank)";
    // Only the first rows of a sorted list need an index.
    let top = format!("{sorted}.slice(0, 5)");
    let wider = format!("{ranked}; done: Default<boolean, false>");
    for (rows, view, fits) in [
        (ranked, "s.lines", true),
        (wider.as_str(), "s.lines", false),
        // The table has a field that this version lacks.
        ("text: string", "s.lines", true),
        (ranked, sorted, true),
        (ranked, top.as_str(), true),
    ] {
        let (plan, lock) = compile(rows, view, Some(lock.clone()));
        let hash = commonfabric_core_ir::plan::executable_hash(&plan)?;
        let installed =
            commonfabric_core_verify::InstalledPlan::from_executable(plan.clone(), hash).unwrap();
        let child = Child {
            label: 0,
            instance: Instance {
                id: Id::from_bytes([1; 32]),
                owner: None,
                lineage: plan.header.lineage,
                plan: hash,
            },
            paths: paths(&Declaration {
                plan: installed.verified(),
                lock: &lock,
                name: "entry#Note",
            }),
            plan,
            bindings: Default::default(),
            rows: Default::default(),
            places: Default::default(),
        };
        let mut reported = Default::default();
        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        assert_eq!(child.fits(&store, &mut reported)?, fits, "{rows} {view}");
        // A second press adds no line.
        assert_eq!(child.fits(&store, &mut reported)?, fits);
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        assert_eq!(lines.len(), usize::from(!fits), "{lines:?}");
        let named = "other fields in entry#Note.lines (relation ";
        assert!(lines.iter().all(|line| line.contains(named)), "{lines:?}");
    }
    Ok(())
}

#[cfg(test)]
fn two_spaces(root: &std::path::Path) -> (crate::directory::Directory, [Space; 2]) {
    some_spaces(root, [1, 2])
}

#[cfg(test)]
fn some_spaces<const N: usize>(
    root: &std::path::Path,
    seeds: [u8; N],
) -> (crate::directory::Directory, [Space; N]) {
    use commonfabric_core_abi::space::{CreateResult, Genesis};
    use commonfabric_core_identity::SigningKey;
    let directory = crate::directory::Directory::open(
        root,
        CreationPolicy {
            default: Some(N),
            ..Default::default()
        },
    )
    .unwrap();
    let create = |seed| {
        let key = SigningKey::from_seed(&[seed; 32]);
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
        assert!(matches!(
            directory.create(PrincipalId(id), &genesis).unwrap(),
            CreateResult::Created { .. }
        ));
        id
    };
    let spaces = seeds.map(create);
    (directory, spaces)
}

#[tokio::test]
async fn a_busy_provider_is_a_dependency_even_when_it_cannot_be_projected() {
    let root = tempfile::tempdir().unwrap();
    let (directory, [target, provider]) = two_spaces(root.path());
    let mut turn = directory.shared.turn(target).await.unwrap();
    let held = directory.shared.turn(provider).await.unwrap();
    let live = turn.slot.live.as_mut().unwrap();
    assert!(live.source(provider).is_none());
    assert!(live.notes.busy_sources.borrow().contains(&provider));
    assert!(live.notes.remote_dependencies.borrow().contains(&provider));
    let notes = &live.notes;
    assert!(!notes.comparable(&[provider].into()));
    assert!(notes.comparable(&[target].into()));
    drop(held);
    assert_eq!(live.source(provider).unwrap().id, provider);
    assert!(directory.shared.available(provider).is_ok());
}

#[tokio::test]
async fn both_loads_of_a_view_find_the_same_spaces_available() {
    let root = tempfile::tempdir().unwrap();
    let (directory, [page, free, busy, lent, closed]) = some_spaces(root.path(), [1, 2, 3, 4, 5]);
    let shared = &directory.shared;
    let turn = shared.turn(page).await.unwrap();
    let live = turn.slot.live.as_ref().unwrap();
    let notes = &live.notes;
    notes
        .sources
        .borrow_mut()
        .insert(lent, shared.available(lent).unwrap());
    let held = shared.available(busy).unwrap();
    shared
        .hold_fences
        .store(true, std::sync::atomic::Ordering::Relaxed);
    shared
        .turn(closed)
        .await
        .unwrap()
        .slot
        .fence(&std::fmt::Error);
    let check = CheckedSources::new(notes);
    assert!(live.source(closed).is_none());
    assert!(live.source(busy).is_none());
    assert!(live.source(free).is_some());
    drop(held);
    assert!(shared.available(free).is_err());
    assert!(live.source(busy).is_none());
    assert!(live.source(free).is_some());
    assert!(live.source(lent).is_some());
    assert!(live.source(closed).is_none());
    assert!(notes.remote.borrow().closed.contains(&closed));
    assert!(!notes.busy_sources.borrow().contains(&closed));
    drop(check);
    assert!(shared.available(free).is_ok());
    assert!(live.source(busy).is_some());
    assert!(shared.available(lent).is_err());
    notes.sources.borrow_mut().clear();
}

#[tokio::test]
async fn a_checked_read_detects_a_new_head_at_the_same_position() {
    let root = tempfile::tempdir().unwrap();
    let (directory, [page, provider]) = two_spaces(root.path());
    let turn = directory.shared.turn(page).await.unwrap();
    let live = turn.slot.live.as_ref().unwrap();
    let check = CheckedSources::new(&live.notes);
    drop(live.acquire_source(provider).unwrap());
    let head = directory.shared.heads.get(provider).unwrap();
    let earlier = Arc::new((*head).clone());
    live.record_head(provider, &earlier).unwrap();
    assert!(!check.republished());
    assert!(live.source(provider).is_none());
    assert!(check.republished());
    assert!(live.source(provider).is_none());
}

#[tokio::test]
async fn spaces_opened_together_stay_reserved_until_their_last_read() {
    use std::time::Duration;
    let root = tempfile::tempdir().unwrap();
    let (directory, [target, twice, once, busy]) = some_spaces(root.path(), [1, 2, 3, 4]);
    let shared = &directory.shared;
    directory.park_idle(Duration::ZERO).unwrap();
    let held = shared.available(busy).unwrap();
    let mut turn = shared.turn(target).await.unwrap();
    turn.slot.wake(shared, target).unwrap();
    let live = turn.slot.live.as_ref().unwrap();
    let mut opened = live.open_together([(twice, 2), (once, 1), (busy, 1)].into());
    // The space that was in use is left for the read to report.
    let reserved: Vec<_> = opened.reads.keys().copied().collect();
    assert_eq!(reserved, {
        let mut open = [twice, once];
        open.sort_unstable();
        open
    });
    for space in [twice, once] {
        assert!(shared.available(space).is_err());
        assert!(live.source(space).unwrap().slot.live.is_some());
    }
    opened.finish(twice);
    opened.finish(once);
    assert!(shared.available(twice).is_err());
    assert!(shared.available(once).is_ok());
    // A view that fails gives back the rest.
    drop(opened);
    assert!(shared.available(twice).is_ok());
    drop(held);
}

/// A view that reads many spaces can take seconds to open them. A press in one
/// that is already open must not wait for the others.
#[tokio::test]
async fn an_open_space_is_free_while_the_others_open() {
    use std::time::Duration;
    let root = tempfile::tempdir().unwrap();
    let (directory, spaces) = some_spaces(root.path(), [1, 2, 3]);
    let shared = &directory.shared;
    directory.park_idle(Duration::ZERO).unwrap();
    let free = std::sync::Mutex::new(vec![]);
    let opened = shared.wake_each(&spaces, |id| {
        let turn = shared.available(id);
        free.lock()
            .unwrap()
            .push(turn.is_ok_and(|turn| turn.slot.live.is_some()));
    });
    assert_eq!(opened.len(), spaces.len());
    assert_eq!(free.into_inner().unwrap(), [true; 3]);

    // An event that still runs keeps its space. The view gets the others.
    let running = shared.available(spaces[1]).unwrap();
    let turns = shared.wake_together(&spaces);
    let mut kept: Vec<_> = turns.iter().map(|turn| turn.id).collect();
    let mut others = vec![spaces[0], spaces[2]];
    kept.sort_unstable();
    others.sort_unstable();
    assert_eq!(kept, others);
    drop(running);
}

#[tokio::test]
async fn a_space_that_becomes_a_projection_while_others_open_is_left_out() -> HostResult<()> {
    let root = tempfile::tempdir()?;
    let (directory, spaces) = some_spaces(root.path(), [1, 2, 3]);
    let [bound, others @ ..] = spaces;
    let shared = &directory.shared;
    directory.park_idle(std::time::Duration::ZERO)?;
    let opened = shared.wake_each(&spaces, |id| {
        if id == bound {
            directory.bind_test_input(id).unwrap();
        }
    });
    assert_eq!(opened.len(), spaces.len());
    let turns = shared.take_open(opened);
    let taken: std::collections::BTreeSet<_> = turns.iter().map(|turn| turn.id).collect();
    assert_eq!(taken, others.into());
    Ok(())
}

/// Opening a cold projection takes the turns of the projections in its chain. A
/// view that reads several spaces of one chain must not hold one of those turns
/// while it still has to open another space of the chain.
#[tokio::test]
async fn a_view_reads_the_spaces_of_a_cold_chain_in_any_order() -> HostResult<()> {
    use std::time::Duration;
    // Each chain lists positions in `spaces`, from the source to the end. The
    // view reads the first two of `spaces`, and `chain` can pass through the
    // third, which the view does not read.
    let chains: [&[usize]; 4] = [&[0, 1], &[1, 0], &[0, 2, 1], &[1, 2, 0]];
    for chain in chains {
        let root = tempfile::tempdir()?;
        let (directory, [target, mut spaces @ ..]) = some_spaces(root.path(), [1, 2, 3, 4, 5, 6]);
        spaces.sort_unstable();
        let [first, last, _, plain @ ..] = spaces;
        let shared = &directory.shared;
        directory.park_idle(Duration::ZERO)?;
        directory.bind_test_input(spaces[chain[0]])?;
        for link in chain.windows(2) {
            directory.bind_test_projection(spaces[link[1]], spaces[link[0]])?;
        }
        // Without a helper the spaces open one at a time, in ascending order.
        let helpers = shared.openers.available_permits() as u32;
        let _helpers = shared.openers.try_acquire_many(helpers)?;
        let mut turn = shared.turn(target).await.unwrap();
        turn.slot.wake(shared, target)?;
        for order in [[last, first], [first, last]] {
            directory.park_idle(Duration::ZERO)?;
            let live = turn.slot.live.as_ref().unwrap();
            // Each pass is a view of its own. One view refuses a space that it
            // finds at two heads, and these spaces have just reopened.
            live.notes.forget_reads();
            let reads = order.into_iter().chain(plain).map(|space| (space, 1));
            let mut opened = live.open_together(reads.collect());
            let together: Vec<_> = opened.reads.keys().copied().collect();
            for space in order {
                let read = live.source(space);
                assert!(
                    read.is_some_and(|source| source.slot.live.is_some()),
                    "chain {chain:?}, reads {:?}, failed at {}",
                    order.map(|read| usize::from(read == last)),
                    usize::from(space == last)
                );
                opened.finish(space);
            }
            // The spaces outside the chain still open together.
            assert_eq!(together, plain);
        }
    }
    Ok(())
}

#[tokio::test]
async fn spaces_open_without_a_helper() {
    let root = tempfile::tempdir().unwrap();
    let (directory, spaces) = some_spaces(root.path(), [1, 2, 3]);
    let shared = &directory.shared;
    directory.park_idle(std::time::Duration::ZERO).unwrap();
    let all = shared.openers.available_permits();
    let taken = shared.openers.try_acquire_many(all as u32).unwrap();
    assert_eq!(shared.wake_together(&spaces).len(), spaces.len());
    drop(taken);
    directory.park_idle(std::time::Duration::ZERO).unwrap();
    assert_eq!(shared.wake_together(&spaces).len(), spaces.len());
    assert_eq!(shared.openers.available_permits(), all);
}

#[tokio::test]
async fn a_read_gives_back_the_turn_it_was_lent() {
    let root = tempfile::tempdir().unwrap();
    let (directory, [target, provider]) = two_spaces(root.path());
    let lent = directory.shared.turn(provider).await.unwrap();
    let mut turn = directory.shared.turn(target).await.unwrap();
    let live = turn.slot.live.as_mut().unwrap();
    live.notes.sources.get_mut().insert(provider, lent);
    for _ in 0..2 {
        assert_eq!(live.source(provider).unwrap().id, provider);
        assert!(directory.shared.available(provider).is_err());
    }
    live.notes.sources.get_mut().clear();
}

#[cfg(test)]
#[allow(dead_code)]
#[expect(
    clippy::duplicate_mod,
    reason = "The socket helpers require a sibling fixture and exec_core keeps its copy private"
)]
#[path = "../../../../tests/browser/fixture.rs"]
mod fixture;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../tests/support/socket.rs"]
mod socket;

#[tokio::test]
async fn foreign_sender_reads_only_their_own_role() -> HostResult<()> {
    foreign_windows(
        include_str!("../../../../../../patterns/system/loom/note.tsx"),
        Check::Sender,
    )
    .await
}

#[tokio::test]
async fn foreign_windows_pin_warm_heads_and_release_the_last_watcher() -> HostResult<()> {
    foreign_windows(
        include_str!("../../../../../../patterns/system/loom/note.tsx"),
        Check::Windows,
    )
    .await
}

#[tokio::test]
async fn warm_foreign_wish_provider_reads_while_the_writer_is_busy() -> HostResult<()> {
    foreign_windows(
        r#"
import {pattern, type PatternState, type Default, type Wish} from "@commonfabric/pattern-language";
type State={name:Default<string,"Note">; alias?:Wish<string,"space","alias">};
export const Note=pattern((s:PatternState<State>)=>({ title:s.alias??s.name }));
"#,
        Check::Windows,
    )
    .await
}

#[tokio::test]
async fn foreign_commit_records_the_published_source_position() -> HostResult<()> {
    foreign_windows(
        include_str!("../../../../../../patterns/system/loom/note.tsx"),
        Check::Basis,
    )
    .await
}

#[tokio::test]
async fn demand_without_freshness_stays_warm_across_clock_ticks() -> HostResult<()> {
    foreign_windows(
        r#"
import {pattern, generateText, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Note=pattern((s:PatternState<{name:Default<string,"Note">}>)=>{
    const answer=generateText({prompt:s.name});
    return {title:answer.result??s.name};
});
"#,
        Check::Clock,
    ).await
}

/// Reports that a test has to start again, because the interval or the period of
/// its request ended too early.
#[cfg(test)]
const LATE: &str = "The interval ended before the page was open";

#[tokio::test]
async fn demand_stays_warm_in_a_pattern_that_renders_another() -> HostResult<()> {
    foreign_windows(
        r#"
import {pattern, generateText, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
const Badge=pattern((s:PatternState<{name:string}>)=>({[UI]:<b>{s.name}</b>}));
export const Note=pattern((s:PatternState<{name:Default<string,"Note">}>)=>{
    const answer=generateText({prompt:s.name});
    return {title:answer.result??s.name,[UI]:<div><Badge name={s.name}/></div>};
});
"#,
        Check::Clock,
    ).await
}

#[test]
fn configured_demand_refreshes_at_the_next_freshness_bucket() {
    crate::directory::on_directory_stack(check_freshness_bucket);
}

#[cfg(test)]
async fn check_freshness_bucket() -> HostResult<()> {
    // The interval starts at time zero and ends a few seconds from now. A slow
    // host can reach the end before the page is open, or while the page reads
    // the answer again. The next attempt has more time for both.
    for (seconds, margin) in [(10, 1000), (40, 4000), (160, 16_000)] {
        let end = (now() / 1000 + seconds) * 1000;
        let provider = r#"
import {pattern, generateText, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Note=pattern((s:PatternState<{name:Default<string,"Note">}>)=>{
    const answer=generateText({prompt:s.name,freshness_interval_ms:END});
    return {title:answer.result??answer.error??s.name};
});
"#
        .replace("END", &end.to_string());
        match foreign_windows(&provider, Check::Freshness { end, margin }).await {
            Err(error) if error.to_string() == LATE => {}
            result => return result,
        }
    }
    Err(LATE.into())
}

/// Only the query of the request reads the time. The page shows the answer.
#[tokio::test]
async fn configured_demand_follows_the_period_that_the_request_reads() -> HostResult<()> {
    let provider = r#"
import {pattern, generateText, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Note=pattern((s:PatternState<{name:Default<string,"Note">}>,{time})=>{
    const answer=generateText({prompt:`${s.name} at ${time({minutes:1})}`});
    return {title:answer.result??answer.error??s.name};
});
"#;
    // An attempt that starts late in a minute can miss its end. The next one
    // needs more time, so it waits for the next minute.
    let mut end = 0u64;
    for margin in [1000, 4000, 16_000] {
        let left = std::time::Duration::from_millis(end.saturating_sub(now()));
        tokio::time::sleep(left).await;
        end = (now() / 60_000 + 1) * 60_000;
        match foreign_windows(provider, Check::Freshness { end, margin }).await {
            Err(error) if error.to_string() == LATE => {}
            result => return result,
        }
    }
    Err(LATE.into())
}

#[cfg(test)]
fn private_note(scope: &str) -> String {
    r#"
import {pattern,generateText,type PatternState,type Default,type PerSpace,type PerUser,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State={name:SCOPE<Private<Default<string,"Note">>>};
export const Note=pattern((s:PatternState<State>)=>{
    const answer=generateText({prompt:s.name});
    return {title:answer.result??answer.error??"accepted"};
});
"#.replace("SCOPE",scope)
}

#[cfg(test)]
async fn private_generation(scope: &str, viewer: u8, recipient: Recipient) -> HostResult<()> {
    let check = Check::Private {
        viewer,
        recipient,
        reader: None,
    };
    foreign_windows(&private_note(scope), check).await
}

#[tokio::test]
async fn changing_a_window_activates_a_newly_eligible_request() -> HostResult<()> {
    foreign_windows(&private_note("PerUser"), Check::WindowDemand).await
}

#[tokio::test]
async fn private_generation_uses_the_request_class() -> HostResult<()> {
    for scope in ["PerSpace", "PerUser"] {
        private_generation(scope, 1, Recipient::Service).await?;
    }
    Ok(())
}

#[test]
fn the_service_and_the_viewer_decide_about_private_generation() {
    crate::directory::on_directory_stack(async || {
        private_generation("PerSpace", 1, Recipient::Everyone).await?;
        // Only this reader can see the note. The person who made the page cannot.
        private_generation("PerUser", 2, Recipient::Service).await
    });
}

/// A session can read for somebody else. The request then has the access of that
/// person, also if the session may read the space itself.
#[test]
fn a_session_that_reads_for_a_person_asks_with_their_access() {
    // Membership can make the delegate the current person. The note belongs
    // to the issuer in both cases.
    let note = r#"
import {pattern,generateText,type PatternState,type Default,type Confidential,type Principal,type UserRole} from "@commonfabric/pattern-language";
type State={
    authors:Principal[];
    name:Confidential<Default<string,"Note">,readonly [UserRole<"authors">]>;
};
export const Note=pattern((s:PatternState<State>)=>{
    const answer=generateText({prompt:s.name});
    return {title:answer.result??answer.error??"accepted"};
});
"#;
    crate::directory::on_directory_stack(async || {
        for member in [false, true] {
            let check = Check::Private {
                viewer: 1,
                recipient: Recipient::Service,
                reader: Some(member),
            };
            foreign_windows(note, check).await?;
        }
        Ok(())
    });
}

#[tokio::test]
async fn intersecting_roles_isolate_identical_generation_requests() -> HostResult<()> {
    foreign_windows(r#"
import {pattern,generateText,type PatternState,type Default,type PerUser,type Confidential,type CurrentPrincipal,type UserRole,type AnyOf,type Principal} from "@commonfabric/pattern-language";
type Viewer={type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal};
type State={
    authors:Principal[];
    editors:Principal[];
    prompt:Confidential<Default<string,"Note">,readonly [UserRole<"authors">]>;
    instruction:PerUser<Confidential<Default<string,"">,readonly [AnyOf<readonly [UserRole<"editors">,Viewer]>]>>;
};
export const Note=pattern((s:PatternState<State>)=>{
    const answer=generateText({prompt:s.prompt,system:s.instruction});
    return {title:answer.result??answer.error??"accepted"};
});
"#,Check::Intersecting).await
}

/// A model service that takes the prompts of these tests and nothing else.
#[cfg(test)]
pub(super) fn model_registry(recipient: Recipient) -> HostResult<crate::connectors::Registry> {
    use crate::connectors::{Connector, Delivery, Registry, Reply, test_service};
    use commonfabric_core_exec::outbox::SinkSpec;

    struct Model(usize);
    impl Connector for Model {
        fn sink_id(&self) -> [u8; 32] {
            [7; 32]
        }
        fn accepts(&self, bytes: &[u8]) -> bool {
            bytes.starts_with(br#"{"prompt":"Note"#)
        }
        fn send(&mut self, request: Delivery<'_>) -> Reply {
            self.0 += 1;
            let text = match self.0 {
                _ if request.bytes.starts_with(br#"{"prompt":"Note again""#) => "renamed",
                1 => "done",
                _ => "second",
            };
            Reply::Immediate(Ok(
                serde_json::to_vec(&serde_json::json!({"text":text})).unwrap()
            ))
        }
        fn decodes(&self, bytes: &[u8]) -> bool {
            [
                &br#"{"text":"done"}"#[..],
                br#"{"text":"second"}"#,
                br#"{"text":"renamed"}"#,
            ]
            .contains(&bytes)
        }
    }
    let mut registry = Registry::default();
    let spec = SinkSpec {
        recipient,
        ..test_service(7, true)
    };
    registry.register("model", std::time::Duration::from_secs(60), spec, Model(0))?;
    Ok(registry)
}

#[cfg(test)]
const SHELF: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default} from "@commonfabric/pattern-language";
type Entry={piece:InstanceRef<{title:string}>};
type State={entries:Default<Entry[],[]>};
const append=handler<Entry,State>(({piece},s)=>{s.entries.push({piece});});
export const Shelf=pattern((s:PatternState<State>)=>({
    append:append(s),title:s.entries.map(row=>row.piece.title).at(0)??"Empty"
}));
"#;

#[tokio::test]
async fn foreign_commits_record_transitive_positions_on_cold_and_warm_reads() -> HostResult<()> {
    foreign_windows(SHELF, Check::Transitive).await
}

#[test]
fn a_blocked_provider_names_only_the_spaces_that_could_not_be_read() {
    let [page, provider, middle, leaf, other] = [1, 2, 3, 4, 5].map(|n| [n; 32]);
    let unread = |space: Space| Attempt {
        asked: [space].into(),
        busy: [space].into(),
        ..Default::default()
    };
    let read = |space: Space| Attempt {
        asked: [space].into(),
        ..Default::default()
    };

    // The page reads the provider, which reads the leaf through another one.
    let mut inner = read(middle);
    assert!(inner.add(provider, middle, &unread(leaf)));
    let mut outer = read(provider);
    assert!(!outer.add(page, other, &read(leaf)));
    assert!(outer.add(page, provider, &inner));
    let blocked = Blocked {
        asked: [middle, leaf].into(),
        obstacles: [leaf].into(),
    };
    assert_eq!(outer.blocked, [(provider, blocked)].into());
    assert_eq!(outer.busy, [provider, leaf].into());

    // A provider that an earlier read could not use is an obstacle as well.
    let mut turn = unread(provider);
    assert!(turn.add(page, provider, &unread(leaf)));
    assert_eq!(turn.blocked[&provider].obstacles, [provider, leaf].into());

    // Two views of a turn can meet different obstacles.
    let behind = || {
        let mut view = read(provider);
        assert!(view.add(page, provider, &unread(leaf)));
        view
    };
    // The refused read of a rule leaves only the blocked provider.
    let mut rule = behind();
    rule.busy.clear();
    for [mut turn, view] in [
        [unread(provider), behind()],
        [behind(), unread(provider)],
        [rule, unread(provider)],
    ] {
        turn.merge(view);
        assert!(turn.busy.contains(&provider));
        assert_eq!(turn.blocked[&provider].obstacles, [provider, leaf].into());
    }

    // The page never waits for itself.
    let mut turn = read(provider);
    assert!(turn.add(page, provider, &unread(page)));
    assert_eq!(turn.blocked[&provider], Blocked::default());
    assert_eq!(turn.busy, [provider].into());
}

// Run a real leaf commit synchronously between the two shelf reads. The
// directory can run with a single worker, so a second socket could deadlock.
#[cfg(test)]
fn advance_source(
    worker: &Worker,
    peer: &Peer,
    write: crate::protocol::EventMessage,
) -> HostResult<()> {
    let directory = worker.directory.upgrade().unwrap();
    let mut writer = directory
        .available(write.space.as_slice().try_into()?)
        .unwrap();
    advance(&mut writer, &directory, peer, write)
}

/// Commits and publishes a write in a space whose turn the caller holds.
#[cfg(test)]
fn advance(
    writer: &mut crate::directory::create::Turn,
    directory: &std::sync::Arc<crate::directory::Shared>,
    peer: &Peer,
    write: crate::protocol::EventMessage,
) -> HostResult<()> {
    writer.slot.update(|live| {
        let effects = live.application.effects.clone();
        let (mut live, _, publication) =
            live.application_event(peer, &write, &directory.policy, &effects, None)?;
        assert!(publication.is_some());
        live.publish_response(write.instance.as_slice().try_into()?)?;
        directory.finish_sources(&mut live)?;
        Ok(live)
    })
}

#[tokio::test]
async fn diamond_retries_the_same_event_when_the_shared_source_advances() -> HostResult<()> {
    foreign_windows(SHELF, Check::Diamond).await
}

#[tokio::test]
async fn triangle_refresh_uses_the_reserved_leaf_through_the_first_provider() -> HostResult<()> {
    foreign_windows(SHELF, Check::Triangle).await
}

/// Lets `delegate` read `space` for the issuer.
#[cfg(test)]
fn read_grant(issuer: u8, delegate: u8, space: Space) -> Vec<u8> {
    use commonfabric_core_identity::{Covered, ReadDelegation, ReadsFor, Role, Scope};
    use socket::key;

    let start = crate::lifecycle::now() / 1000 * 1000;
    let scope = Scope {
        spaces: Covered::Only(vec![crate::auth::did(&space).parse().unwrap()]),
        role: Role::Reader,
        further: false,
        verbs: Covered::Only(vec![]),
        reads: None,
    };
    let grant = ReadDelegation::issue(
        &key(issuer),
        key(delegate).did().clone(),
        Some(key(99).did().clone()),
        ReadsFor,
        scope,
        start,
        Some(start + 60_000),
    );
    grant.unwrap().encode().unwrap()
}

/// A deployment in which nobody took a delegation back.
#[cfg(test)]
struct NoneRevoked;

#[cfg(test)]
impl crate::lifecycle::chain::Revocations for NoneRevoked {
    fn revoked(
        &self,
        _: &commonfabric_core_identity::MlDsa65Did,
        _: commonfabric_core_identity::DelegationId,
        _: &commonfabric_core_identity::MlDsa65Did,
    ) -> Option<bool> {
        Some(false)
    }

    fn record(
        &self,
        _: &commonfabric_core_identity::MlDsa65Did,
        _: &commonfabric_core_identity::Target,
    ) -> HostResult<()> {
        Ok(())
    }
}

#[cfg(test)]
enum Check {
    Intersecting,
    WindowDemand,
    Private {
        viewer: u8,
        recipient: Recipient,
        /// Whether the second person opens the page for the viewer, and whether
        /// they are a reader of the space.
        reader: Option<bool>,
    },
    Sender,
    Wave,
    Windows,
    Clock,
    /// A request whose interval or period ends at `end`. The page reads the
    /// answer again `margin` before that. Both are in milliseconds.
    Freshness {
        end: u64,
        margin: u64,
    },
    Basis,
    Transitive,
    Diamond,
    Triangle,
    Between,
    /// As above, where a rule of the space in the middle copies the title.
    Rule,
    /// The page opens while the space of the title is closed after a failure.
    /// The directory delivers the page if its reference is optional.
    Fenced {
        optional: bool,
        middle: Middle,
    },
    /// The space of the title closes while the page is open. It is `fenced` after
    /// a failure, or in use. The page reads it itself, or through a third space.
    Closes {
        fenced: bool,
        direct: bool,
    },
    /// A page with a request and the title of a note in another space, which can be
    /// private to the reader. The request `reads` the title or has a text of its
    /// own. The service is `admitted` if it may have a private title.
    Prompt {
        private: bool,
        admitted: bool,
        reads: bool,
    },
    /// Presses `verb` while another request uses the person's home.
    Home {
        verb: &'static str,
    },
    /// Opens a root and a page with a text editor while the space of the title
    /// that they show is in use.
    Queued,
    /// Two people see an instance that shows each of them the name in their own
    /// profile, and the space of one profile moves away.
    Profiles,
    /// A press while the space of the title is in use, or one that makes a rule
    /// of the page run.
    Press {
        rule: bool,
    },
    /// A call into a third space, whose outcome arrives while the space of the
    /// title is in use.
    Call,
}

/// What the page of a [`Check::Fenced`] refers to.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
enum Middle {
    /// The closed space itself.
    None,
    /// An instance in a third space, whose title needs the one of the closed
    /// space.
    Bare,
    /// As above, with another text for a title that is not available.
    Fallback,
}

// The reader reaches the leaf through a page in a third space. Its last value
// stays until both spaces can be read, so the first update has the new title.
#[tokio::test]
async fn a_busy_space_between_reader_and_source_does_not_withdraw_the_title() -> HostResult<()> {
    foreign_windows(RENAMED, Check::Between).await
}

#[cfg(test)]
const RENAMED: &str = r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State={name:Default<string,"Before">};
const rename=handler<void,State>((_,s)=>{s.name="After";});
export const Note=pattern((s:PatternState<State>)=>({rename:rename(s),title:s.name,names:[s.name]}));
"#;

// The browser uses the values that a press left in the tab only in the frame
// with the outcome, so they do not wait with the title.
#[test]
fn a_busy_source_does_not_hold_back_what_a_press_left_in_the_tab() {
    crate::directory::on_directory_stack(|| foreign_windows(RENAMED, Check::Press { rule: false }));
}

// An event with a call reads every input of the page. While one is in use, the
// server answers `busy`, and the call has left nothing yet.
#[test]
fn a_call_that_was_busy_leaves_its_values_when_it_is_sent_again() {
    crate::directory::on_directory_stack(|| foreign_windows(RENAMED, Check::Call));
}

// The event of the rule reaches the page before the outcome of the press. It has
// no tab, so its handler reads no value per tab and leaves none.
#[tokio::test]
async fn a_rule_does_not_separate_what_a_press_left_in_the_tab_from_its_outcome() -> HostResult<()>
{
    foreign_windows(RENAMED, Check::Press { rule: true }).await
}

/// Nobody has a page of the space in the middle open. Its rule copies the title.
#[tokio::test]
async fn a_page_follows_what_a_rule_of_another_space_changes() -> HostResult<()> {
    foreign_windows(RENAMED, Check::Rule).await
}

/// Neither the page nor the space in the middle changes when the space of the
/// title opens again. Until then the space in the middle shows another text.
#[tokio::test]
async fn a_page_follows_a_space_that_was_closed_when_the_page_opened() -> HostResult<()> {
    for optional in [false, true] {
        let middle = Middle::Fallback;
        foreign_windows(RENAMED, Check::Fenced { optional, middle }).await?;
    }
    Ok(())
}

/// The page shows its own text and a gap for the title (VIEW-79), and the title
/// once the space opens again.
#[tokio::test]
async fn a_page_opens_without_the_title_of_a_closed_space() -> HostResult<()> {
    for middle in [Middle::None, Middle::Bare] {
        for optional in [false, true] {
            foreign_windows(RENAMED, Check::Fenced { optional, middle }).await?;
        }
    }
    Ok(())
}

/// The space of the title closes while the page is open. The other values of the
/// page still change. The title is missing until the space opens again (XSPACE-56).
/// If the space is only in use, the page keeps the title.
#[tokio::test]
async fn an_open_page_changes_while_the_space_of_its_title_is_closed() -> HostResult<()> {
    for fenced in [false, true] {
        for direct in [false, true] {
            foreign_windows(RENAMED, Check::Closes { fenced, direct }).await?;
        }
    }
    Ok(())
}

/// The prompt is the title of an instance in another space. A new title asks
/// again, also if that space is in use when the request is to be sent. A person
/// who may not read the title gets no page and causes no request.
#[test]
fn a_request_can_read_an_instance_of_another_space() {
    crate::directory::on_directory_stack(check_request_across_spaces);
}

#[cfg(test)]
async fn check_request_across_spaces() -> HostResult<()> {
    let leaf = r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State={name:Default<string,"Note">};
const rename=handler<void,State>((_,s)=>{s.name="Note again";});
export const Note=pattern((s:PatternState<State>)=>({rename:rename(s),title:s.name}));
"#;
    // The page also shows the title if its request does not read it. Such a
    // request does not wait for the other space.
    for reads in [true, false] {
        let check = Check::Prompt {
            private: false,
            admitted: true,
            reads,
        };
        foreign_windows(leaf, check).await?;
    }
    Ok(())
}

/// The title keeps its label on the way into the page of another space. A
/// service that may not have it gets no request, and the page reads why.
#[tokio::test]
async fn a_private_title_of_another_space_goes_only_to_a_service_that_may_have_it() -> HostResult<()>
{
    let leaf = r#"
import {pattern, type PatternState, type Default, type PerSpace, type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State={name:PerSpace<Private<Default<string,"Note">>>};
export const Note=pattern((s:PatternState<State>)=>({title:s.name}));
"#;
    for admitted in [false, true] {
        let check = Check::Prompt {
            private: true,
            admitted,
            reads: true,
        };
        foreign_windows(leaf, check).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_home_in_use_defers_the_page_and_its_events() -> HostResult<()> {
    let page = include_str!("../../../tests/fixtures/home-title.tsx");
    foreign_windows(page, Check::Home { verb: "add" }).await
}

// The wish has no value while the home is in use. This does not refuse the event.
#[tokio::test]
async fn a_home_in_use_defers_an_event_that_requires_its_value() -> HostResult<()> {
    let page = include_str!("../../../tests/fixtures/home-title.tsx");
    foreign_windows(page, Check::Home { verb: "sign" }).await
}

/// CLIENT-25. A one-shot read retries. A live page shows the gap until the
/// title arrives.
#[test]
fn a_root_and_a_page_with_an_editor_wait_for_a_space_in_use() {
    let marked = r#"
import {pattern, handler, type PatternState, type Default, type PerUser} from "@commonfabric/pattern-language";
type State={name:Default<string,"Before">;mine:PerUser<Default<string,"nothing">>};
const mark=handler<{text:string},State>(({text},s)=>{s.mine=text;});
export const Note=pattern((s:PatternState<State>)=>({mark:mark(s),title:s.name+" "+s.mine}));
"#;
    crate::directory::on_directory_stack(|| foreign_windows(marked, Check::Queued));
}

#[tokio::test]
async fn a_profile_that_cannot_be_read_puts_off_only_the_view_of_its_person() -> HostResult<()> {
    let instance = include_str!("../../../tests/fixtures/profile-title.tsx");
    foreign_windows(instance, Check::Profiles).await
}

#[tokio::test]
async fn live_diamond_releases_both_updated_titles_in_one_frame() -> HostResult<()> {
    foreign_windows(SHELF, Check::Wave).await
}

/// Serves each space from its first use until a test withdraws it.
#[cfg(test)]
#[derive(Default)]
struct Served {
    table: crate::interconnect::GateTable,
    seen: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

#[cfg(test)]
impl Served {
    fn table(&self, space: &str) -> &crate::interconnect::GateTable {
        if self.seen.lock().unwrap().insert(space.into()) {
            self.table.open(space, 1);
        }
        &self.table
    }
}

#[cfg(test)]
impl crate::interconnect::InterconnectGate for Served {
    fn check(&self, space: &str, epoch: u64) -> Result<(), crate::interconnect::GateRefusal> {
        self.table(space).check(space, epoch)
    }
    fn admit_write(
        &self,
        space: &str,
        epoch: u64,
    ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
        self.table(space).admit_write(space, epoch)
    }
    fn admit_local(
        &self,
        space: &str,
    ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
        self.table(space).admit_local(space)
    }
    fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
        self.table(space).changes(space)
    }
    fn drained<'a>(&'a self, space: &str) -> futures_util::future::BoxFuture<'a, ()> {
        self.table(space).drained(space)
    }
}

#[cfg(test)]
async fn foreign_windows(provider: &str, check: Check) -> HostResult<()> {
    use crate::{
        auth::Auth,
        compile::{CompileConfig, CompileMode},
        directory::Directory,
        lifecycle::{SessionConfig, chain::Policy},
        protocol::{
            ClientMessage, FrameMessage, Outcome, ReadOptions, Refusal, ServerMessage,
            SubscribeMessage, ViewWindow, WindowMessage,
        },
    };
    use commonfabric_core_abi::session::ClientKind;
    use commonfabric_core_client::{
        Address, BusyRetry, Client, Condition, Credentials, Entity, Journal, Save, SourceBundle,
        at, parse_lenient, space,
    };
    use commonfabric_core_exec::space_instance::{ReviewSurface, Role};
    use futures_util::SinkExt;
    use serde_json::json;
    use socket::key;
    use tokio_tungstenite::tungstenite::Message;

    async fn install(client: &mut Client, n: u8, text: &str) -> HostResult<Address> {
        install_with_bindings(client, n, text, None).await
    }

    // Saves a source in a space of its own, or as the root of the person's
    // home. Returns the space's `instantiate` verb and the saved reply.
    async fn save_source(
        client: &mut Client,
        home: bool,
        n: u8,
        text: &str,
    ) -> HostResult<(Address, serde_json::Value)> {
        let lineage = home.then_some([n; 32]);
        let lock = lineage.map(|id| PlanLock::new(crate::auth::hex(&id)).unwrap());
        let created = client.create(home, lineage, [n; 32]).await?;
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None)?;
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), text.into())].into(),
                lock: lock.map(|lock| lock.to_json().unwrap().into_bytes()),
            },
            condition: Condition::First,
            check: false,
            update_lock: home,
            edits: vec![],
            event_id: [n + 1; 32],
        };
        let saved = client.send_save(&base, save).await?;
        assert_eq!(saved["status"], "committed", "{saved}");
        let verb = at(&base, Entity::SpaceInstance, vec!["instantiate".into()])?;
        Ok((verb, saved))
    }

    /// Makes the person's home, which offers a profile that gives them a name.
    async fn install_profile(client: &mut Client, n: u8, name: &str) -> HostResult<Space> {
        const OFFER: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
interface State {card?:Card}
const choose=handler<{card:Card},State>(({card},s)=>{s.card=card;});
export const Home=pattern((s:PatternState<State>)=>({choose:choose(s),profile:s.card}));
"#;
        const PROFILE: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Profile=pattern((s:PatternState<{title:Default<string,"NAME">}>)=>({title:s.title}));
"#;
        let profile = install(client, n, &PROFILE.replace("NAME", name)).await?;
        let (create, saved) = save_source(client, true, n + 5, OFFER).await?;
        let args = json!({"lineage":saved["lineage"], "bindings":{}, "root":true});
        let made = client
            .call(&create, args, [n + 7; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(made["status"], "committed", "{made}");
        let choose = format!("{}/choose", made["instance"].as_str().unwrap());
        let choose = parse_lenient(&choose, None)?;
        let args = json!({"card":profile.to_string()});
        let chosen = client
            .call(&choose, args, [n + 8; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(chosen["status"], "committed", "{chosen}");
        space(&profile)
    }

    /// Gives the second person a role in the space of `base`.
    async fn admit(client: &mut Client, base: &Address, role: Role, n: u8) -> HostResult<()> {
        let grant = at(base, Entity::SpaceInstance, vec!["grant".into()])?;
        let subject = hex::encode(key(2).did().digest());
        let args = json!({"subject":subject, "role":role as u8});
        let reply = client
            .call_reviewed(&grant, args, [n; 32], ReviewSurface::Native, &mut |_| {
                Ok(true)
            })
            .await?;
        assert_eq!(reply.json["status"], "committed", "{}", reply.json);
        Ok(())
    }

    /// Installs a page whose inputs are bound to other instances.
    async fn install_bound(
        client: &mut Client,
        n: u8,
        text: &str,
        inputs: &[(&str, &Address)],
    ) -> HostResult<(Address, PlanLock)> {
        let (create, saved) = save_source(client, false, n, text).await?;
        let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
        let input = |name| lock.exports.active[&format!("input:entry#Page.{name}")].to_string();
        let bindings: BTreeMap<_, _> = inputs
            .iter()
            .map(|(name, bound)| (input(name), bound.to_string()))
            .collect();
        let args = json!({"lineage": saved["lineage"], "bindings": bindings, "root": false});
        let reply = client
            .call(&create, args, [n + 2; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
        let instance = parse_lenient(reply["instance"].as_str().unwrap(), None)?;
        Ok((instance, lock))
    }

    async fn install_with_bindings(
        client: &mut Client,
        n: u8,
        text: &str,
        check: Option<&Check>,
    ) -> HostResult<Address> {
        let (verb, saved) = save_source(client, false, n, text).await?;
        let bindings = if let Some(Check::Private {
            viewer,
            reader: Some(_),
            ..
        }) = check
        {
            let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
            let authors = lock.exports.active["input:entry#Note.authors"].to_string();
            json!({(authors): [key(*viewer).did().to_string()]})
        } else if matches!(check, Some(Check::Intersecting)) {
            let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
            let input =
                |name: &str| lock.exports.active[&format!("input:entry#Note.{name}")].to_string();
            let did = |n| key(n).did().to_string();
            let bindings =
                |authors| json!({(input("authors")):authors, (input("editors")):[did(1),did(3)]});
            for (event, roster) in [
                (71, json!(["not-a-did"])),
                (72, json!([did(1), "not-a-did"])),
            ] {
                let args =
                    json!({"lineage":saved["lineage"],"bindings":bindings(roster),"root":false});
                let refused = client
                    .call(&verb, args, [event; 32], &mut |_| Ok(false))
                    .await?;
                assert_eq!(refused["class"], "invalid", "{refused}");
            }
            bindings(json!([did(1), did(2)]))
        } else {
            json!({})
        };
        let args = json!({"lineage":saved["lineage"], "bindings":bindings, "root":false});
        let app = client
            .call(&verb, args, [n + 2; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(app["status"], "committed", "{app}");
        Ok(parse_lenient(app["instance"].as_str().unwrap(), None)?)
    }

    /// Waits for a change of an open page that `shows` accepts.
    async fn follow(tab: &mut socket::Socket, shows: impl Fn(&[u8]) -> bool) {
        let shown = async {
            loop {
                let ServerMessage::Frame(frame) = socket::receive(tab).await else {
                    panic!("the page ended")
                };
                if frame.deltas.iter().any(|d| shows(&d.delta)) {
                    return;
                }
            }
        };
        let limit = std::time::Duration::from_secs(20);
        tokio::time::timeout(limit, shown)
            .await
            .expect("the page did not follow");
    }

    /// Opens pages that the queue delivers while the space of `note` is in use.
    async fn open_queued(
        client: &mut Client,
        shared: &crate::directory::create::Shared,
        endpoint: &str,
        note: &Address,
    ) -> HostResult<()> {
        const SHOWING: &str = r#"
import {pattern, handler, UI, type Default, type InstanceRef, type PatternState, type Text, type Wish} from "@commonfabric/pattern-language";
type Card=InstanceRef<{title:string}>;
type State={card?:Card;body:Default<Text,"">};
const show=handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
export const Page=pattern((s:PatternState<State>)=>({
    show:show(s),
    [UI]:<main>EXTRA<p>{s.card===undefined?"none":s.card.title}</p></main>
}));
"#;
        const EDITOR: &str = "<cf-code-editor $value={s.body}/>";
        let wishing = SHOWING
            .replace(
                "type State={",
                r#"type State={name:Wish<string,"space","title">;"#,
            )
            .replace("EXTRA", &format!("{EDITOR}<i>{{s.name}}</i>"));
        // The first page is the root of the person's home. The space of the last
        // page has no root, so nothing answers its wish, whichever space is in use.
        // A page that tests the title opens at once and shows it later.
        let testing = |extra: &str| {
            SHOWING
                .replace("EXTRA", extra)
                .replace("import {", "import {isUnavailable, ")
                .replace(
                    ":s.card.title}",
                    r#":isUnavailable(s.card.title)?"gone":s.card.title}"#,
                )
        };
        let shows = |bytes: &[u8], title: &str| {
            let title: Vec<_> = title.encode_utf16().flat_map(u16::to_le_bytes).collect();
            bytes.windows(title.len()).any(|bytes| bytes == title)
        };
        let mut current = "Before nothing".to_string();
        for (n, root, wishes, tests, source) in [
            (20, true, false, false, SHOWING.replace("EXTRA", "")),
            (30, false, false, false, SHOWING.replace("EXTRA", EDITOR)),
            (40, false, true, false, wishing),
            (50, false, false, true, testing(EDITOR)),
        ] {
            let (create, saved) = save_source(client, root, n, &source).await?;
            let args = json!({"lineage":saved["lineage"], "bindings":{}, "root":root});
            let made = client
                .call(&create, args, [n + 2; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(made["status"], "committed", "{made}");
            let page = parse_lenient(made["instance"].as_str().unwrap(), None)?;
            let show = parse_lenient(&format!("{page}/show"), None)?;
            let args = json!({"card":note.to_string()});
            let shown = client
                .call(&show, args, [n + 3; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(shown["status"], "committed", "{shown}");
            let Some(Entity::Row(instance)) = page.entity() else {
                panic!()
            };
            let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
            let subscribe = SubscribeMessage {
                sub_id: 1,
                request_id: 41,
                space: space(&page)?.to_vec(),
                instance: instance.to_vec(),
                view: lock.views.active["entry#Page.[UI]"],
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 1,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            };
            // A refresh can hold the page while it waits for the note. Finish
            // the one-shot read before the live page starts that refresh.
            if !wishes && !tests {
                let mut reader = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
                let once = subscribe
                    .encode_read(&ReadOptions {
                        once: true,
                        ..Default::default()
                    })
                    .unwrap();
                let held = shared.turn(space(note)?).await?;
                let reply = exchange(&mut reader, once.clone()).await;
                let ServerMessage::Refusal(refusal) = &reply else {
                    panic!("page {n}: {reply:?}")
                };
                assert_eq!((refusal.sub_id, refusal.request_id), (1, 41));
                assert!(
                    matches!(refusal.reason, Refusal::Busy { .. }),
                    "page {n}: {reply:?}"
                );
                drop(held);

                // The same request succeeds on the same connection.
                let reply = exchange(&mut reader, once).await;
                assert!(
                    matches!(&reply, ServerMessage::First(first) if shows(&first.rows, &current)),
                    "page {n}: {reply:?}"
                );
            }

            let mut tab = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
            let held = shared.turn(space(note)?).await?;
            let live = subscribe.encode_read(&ReadOptions::default()).unwrap();
            let reply = exchange(&mut tab, live).await;
            drop(held);
            if wishes {
                let ServerMessage::Refusal(refusal) = &reply else {
                    panic!("page {n}: {reply:?}")
                };
                assert_eq!((refusal.sub_id, refusal.request_id), (1, 41));
                assert_eq!(refusal.reason, Refusal::Refused);
                continue;
            }
            let ServerMessage::First(first) = reply else {
                panic!("page {n}: {reply:?}")
            };
            if tests {
                assert!(shows(&first.rows, "gone"));
            } else {
                // The editor also sends prediction rows. Read the view's
                // fields for the editor and the title without those rows.
                let (rows, _) = commonfabric_core_abi::describe::project_rows(
                    &first.rows,
                    false,
                    subscribe.view,
                    &[0, 1].into(),
                    subscribe.window.count,
                )
                .unwrap();
                assert_eq!(
                    reasons(&rows, false),
                    [UnavailableReason::Syncing],
                    "page {n}"
                );
            }
            follow(&mut tab, |delta| shows(delta, &current)).await;

            // From then on, the page follows what its reader stores there.
            let mark = parse_lenient(&format!("{note}/mark"), None)?;
            let args = json!({"text":format!("mark{n}")});
            let marked = client
                .call(&mark, args, [n + 4; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(marked["status"], "committed", "{marked}");
            current = format!("Before mark{n}");
            follow(&mut tab, |delta| shows(delta, &current)).await;
        }
        Ok(())
    }

    let root = tempfile::tempdir()?;
    let gate =
        matches!(check, Check::Diamond | Check::Profiles).then(|| Arc::new(Served::default()));
    let directory = Directory::gated(
        root.path(),
        CreationPolicy {
            default: Some(5),
            sender_role: matches!(check, Check::Sender),
            ..Default::default()
        },
        gate.clone()
            .map(|gate| gate as Arc<dyn crate::interconnect::InterconnectGate>),
    )?;
    let shared = directory.shared.clone();
    let public = tempfile::tempdir()?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("ws://{}", listener.local_addr()?);
    let stop = tokio_util::sync::CancellationToken::new();
    let server = tokio::spawn(crate::http::serve(
        listener,
        public.path().into(),
        Auth::new(
            key(99),
            SessionConfig {
                delegations: Some(Policy {
                    represents_ms: 0,
                    acts_for_ms: 0,
                    reads_for_ms: 60_000,
                    revocations: Arc::new(NoneRevoked),
                }),
                ..Default::default()
            },
        )?,
        directory,
        CompileConfig {
            mode: CompileMode::InProcess,
            ..Default::default()
        },
        stop.clone().cancelled_owned(),
    ));
    let connect = |signer, journal: &str| {
        Client::connect(
            &endpoint,
            Arc::new(Credentials {
                signer: key(signer),
                chain: vec![],
                scope: None,
                deployment: Some(key(99).did().clone()),
            }),
            Journal(root.path().join(journal)),
            None,
        )
    };
    let mut client = connect(1, "journal").await?;
    let intersecting = matches!(check, Check::Intersecting);
    let mut note = install_with_bindings(&mut client, 10, provider, Some(&check)).await?;
    if matches!(check, Check::Queued) {
        Box::pin(open_queued(&mut client, &shared, &endpoint, &note)).await?;
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if let Check::Home { verb } = check {
        let desc = client.describe_labeled(&note).await?;
        let Some(Entity::Row(id)) = note.entity() else {
            panic!()
        };
        let export = |name| desc.exports.iter().find(|e| e.name == name).unwrap().id;
        let consumer = space(&note)?;
        let subscribe = SubscribeMessage {
            sub_id: 1,
            request_id: 41,
            space: consumer.to_vec(),
            instance: id.to_vec(),
            view: export("title"),
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let sized = SubscribeMessage {
            sub_id: 2,
            view: export("size"),
            ..subscribe.clone()
        }
        .encode_read(&ReadOptions::default())
        .unwrap();
        let subscribe = subscribe.encode_read(&ReadOptions::default()).unwrap();
        let call = |verb, nonce| {
            ClientMessage::Event(event(consumer, *id, export(verb), desc.plan_hash, nonce))
        };
        let press = |nonce| call(verb, nonce);
        let batch = || shared.heads.get(consumer).unwrap().root.positions().batch;
        let before = batch();
        let mut socket = socket::open_kind(format!("{endpoint}/ws"), 1, ClientKind::Row)
            .await
            .0;

        const TITLED: &str = r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
export const Home=pattern((s:PatternState<{title:Default<string,"Ada">}>)=>({title:s.title}));
"#;
        let (create, saved) = save_source(&mut client, true, 20, TITLED).await?;
        let args = json!({"lineage":saved["lineage"], "bindings":{}, "root":true});
        let made = client
            .call(&create, args, [22; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(made["status"], "committed", "{made}");
        let home = space(&parse_lenient(made["instance"].as_str().unwrap(), None)?)?;

        // The page must load the home, which another request is using. The home
        // is in memory once the request that made it has left. A sweep skips a
        // space that a request has not left yet.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            drop(shared.turn(home).await?);
            shared.sweep(std::time::Duration::ZERO)?;
            if shared.homes.get(home).is_none() {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "home not parked");
        }
        let held = shared.turn(home).await?;
        let reply = exchange(&mut socket, subscribe.clone()).await;
        assert!(
            matches!(&reply, ServerMessage::Refusal(m)
                if (m.sub_id, m.request_id) == (1, 41)
                    && matches!(m.reason, Refusal::Busy { .. })),
            "{reply:?}"
        );
        let first = answer(&mut socket, &press(33)).await;
        assert!(
            matches!(first.outcomes[0].kind, Outcome::Busy { .. }),
            "{first:?}"
        );
        drop(held);

        // The home is free, but the later press must not pass the first one.
        let second = answer(&mut socket, &press(34)).await;
        assert!(
            matches!(second.outcomes[0].kind, Outcome::Busy { .. }),
            "{second:?}"
        );
        assert_eq!(batch(), before);

        // The same messages succeed on the same connection.
        assert_eq!(titles(exchange(&mut socket, subscribe).await), ["Ada"]);
        for (nonce, commits) in [(33, 1), (33, 1), (34, 2)] {
            let frame = settle(&mut socket, &press(nonce)).await;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                "{frame:?}"
            );
            assert_eq!(batch(), before + commits);
        }

        // The home's title is no number. The log names that wish once for an
        // event and a page, and not again for the next event (VIEW-79).
        let known = || shared.homes.misfits.lock().unwrap().clone();
        shared.homes.misfits.lock().unwrap().clear();
        let refused = settle(&mut socket, &call("measure", 35)).await;
        assert!(
            matches!(refused.outcomes[0].kind, Outcome::Refused { .. }),
            "{refused:?}"
        );
        let found = known();
        assert_eq!(found.len(), 1);
        assert_eq!(found.first().unwrap().plan, desc.plan_hash);
        shared.homes.misfits.lock().unwrap().clear();
        assert_eq!(titles(exchange(&mut socket, sized).await), ["Unknown"]);
        assert_eq!(known(), found);
        settle(&mut socket, &call("measure", 36)).await;
        assert_eq!(known(), found);
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if matches!(check, Check::Profiles) {
        const PAGE: &str = r#"
import {pattern, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
interface State {card?:InstanceRef<{title:string}>}
export const Page=pattern((s:PatternState<State>)=>({shown:s.card?.title ?? "None"}));
"#;
        let ada = install_profile(&mut client, 20, "Ada").await?;
        let mut other = connect(2, "other").await?;
        install_profile(&mut other, 30, "Grace").await?;
        let (page, _) = install_bound(&mut client, 40, PAGE, &[("card", &note)]).await?;
        for (n, base) in [(50, &note), (51, &page)] {
            admit(&mut client, base, Role::Writer, n).await?;
        }
        let desc = client.describe_labeled(&note).await?;
        let Some(Entity::Row(id)) = note.entity() else {
            panic!()
        };
        let add = desc.exports.iter().find(|e| e.name == "add").unwrap().id;
        let press = ClientMessage::Event(event(space(&note)?, *id, add, desc.plan_hash, 33));
        let desc = client.describe_labeled(&page).await?;
        let Some(Entity::Row(id)) = page.entity() else {
            panic!()
        };
        let subscribe = SubscribeMessage {
            sub_id: 1,
            request_id: 41,
            space: space(&page)?.to_vec(),
            instance: id.to_vec(),
            view: desc.exports.iter().find(|e| e.name == "shown").unwrap().id,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
        .encode_read(&ReadOptions::default())
        .unwrap();
        // The views are computed in the order of their session identifiers, which
        // are random. One of Ada's has to come before one of Grace's.
        let mut viewers = vec![];
        loop {
            for (person, name) in [(1, "Ada"), (2, "Grace")] {
                let opened = socket::open_kind(format!("{endpoint}/ws"), person, ClientKind::Row);
                let mut socket = opened.await.0;
                let first = exchange(&mut socket, subscribe.clone()).await;
                assert_eq!(titles(first), [format!("{name} 0")]);
                viewers.push((name, socket));
            }
            let turn = shared.turn(space(&page)?).await?;
            let subscribers = turn.slot.live.as_ref().unwrap().subscribers.values();
            let people: Vec<_> = subscribers
                .filter_map(|s| Some(s.peer.upgrade()?.session.principal.0))
                .collect();
            let is = |n| move |person: &Space| *person == key(n).did().digest();
            if people.iter().position(is(1)) < people.iter().rposition(is(2)) {
                break;
            }
        }
        /// Waits until a viewer sees `text`.
        async fn sees(socket: &mut socket::Socket, text: &str) {
            let wait = async {
                loop {
                    let ServerMessage::Frame(frame) = socket::receive(socket).await else {
                        panic!("Expected a frame")
                    };
                    if frame.deltas.iter().any(|d| has_text(&d.delta, true, text)) {
                        break;
                    }
                }
            };
            let limit = std::time::Duration::from_secs(20);
            let seen = tokio::time::timeout(limit, wait).await;
            seen.unwrap_or_else(|_| panic!("{text} was not shown"));
        }

        // Ada's profile moves to another server. Then the instance changes, and
        // the page has to read it again for both people.
        let gate = gate.as_ref().unwrap();
        gate.table.seal(&did(&ada));
        shared.evict(ada).await?;
        let frame = settle(&mut viewers[1].1, &press).await;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
        for (_, socket) in viewers.iter_mut().filter(|(name, _)| *name == "Grace") {
            sees(socket, "Grace 1").await;
        }

        gate.table.open(&did(&ada), 2);
        for (_, socket) in viewers.iter_mut().filter(|(name, _)| *name == "Ada") {
            sees(socket, "Ada 1").await;
        }
        stop.cancel();
        server.await??;
        return Ok(());
    }
    let private = match check {
        Check::Private {
            viewer,
            recipient,
            reader,
        } => Some((viewer, recipient, reader)),
        Check::Intersecting | Check::WindowDemand => Some((1, Recipient::Service, None)),
        _ => None,
    };
    if let Some((viewer, recipient, reader)) = private {
        use commonfabric_core_kernel::Atom;
        use commonfabric_core_store::{events::PrincipalId, members::Subject, schema::Role};
        let desc = client.describe_labeled(&note).await?;
        let Some(Entity::Row(id)) = note.entity() else {
            panic!()
        };
        let space = space(&note)?;
        let who = Atom::User(key(viewer).did().to_string());
        let pair = |n| vec![who.clone(), Atom::User(key(n).did().to_string())];
        let joined = commonfabric_core_kernel::FactoredLabel::try_from(Label {
            confidentiality: vec![pair(2), pair(3)],
            ..Default::default()
        })?;
        let mut turn = shared.turn(space).await.unwrap();
        turn.slot.update(|mut live| {
            if !matches!(check, Check::WindowDemand) {
                live.application.effects = Arc::new(model_registry(recipient)?);
            }
            let mut store = live.core.into_store()?;
            if viewer != 1 || intersecting || reader == Some(true) {
                store.set_member(
                    Subject::Principal(PrincipalId(key(2).did().digest())),
                    Some(Role::Reader),
                )?;
            }
            let mut labels = LabelStore::open(&store)?;
            if intersecting {
                assert!(labels.find_class(&joined).is_none());
            }
            labels.write(&mut store, |tx| {
                tx.intern_class(Label {
                    confidentiality: vec![vec![who]],
                    ..Default::default()
                })
            })?;
            live.core = commonfabric_core_exec::space_instance::SpaceInstance::open(store, false)?;
            Ok(live)
        })?;
        let before = turn
            .slot
            .live
            .as_ref()
            .unwrap()
            .core
            .store()
            .read(|s| s.image_positions())?;
        drop(turn);
        let grant = reader.map(|_| read_grant(viewer, 2, space));
        let opener = if reader.is_some() { 2 } else { viewer };
        let open = || async {
            let url = format!("{endpoint}/ws");
            let opened = socket::open_with_reader(url, opener, ClientKind::Row, grant.as_deref());
            opened.await.0
        };
        let mut socket = open().await;
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 41,
            space: space.to_vec(),
            instance: id.to_vec(),
            view: desc.exports.iter().find(|e| e.name == "title").unwrap().id,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
        .encode_read(&ReadOptions::default())
        .unwrap();
        let issued = recipient == Recipient::Service;
        let initial = titles(exchange(&mut socket, request.clone()).await);
        if matches!(check, Check::WindowDemand) {
            // Introduce a missing response between reads without waiting for
            // the wall clock to cross a freshness boundary.
            assert_eq!(initial, ["MissingService"]);
            let mut turn = shared.turn(space).await.unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            live.application.effects = Arc::new(model_registry(recipient)?);
            drop(turn);
            let window = ClientMessage::Window(WindowMessage {
                sub_id: 1,
                request_id: 42,
                window: ViewWindow {
                    cursor: vec![],
                    count: 1,
                },
            })
            .encode()?;
            let ServerMessage::Frame(frame) = exchange(&mut socket, window).await else {
                panic!("Expected a window update")
            };
            assert_eq!(frame.deltas[0].request_id, Some(42));
        } else {
            assert_eq!(initial, [if issued { "accepted" } else { "Denied" }]);
        }
        let mut turn = shared.turn(space).await.unwrap();
        if issued && !matches!(check, Check::WindowDemand) {
            turn.slot.update(|live| {
                live.drive_connectors(
                    &shared.policy,
                    &mut None,
                    std::task::Waker::noop(),
                    &mut None,
                    &mut None,
                )
            })?;
        }
        let live = turn.slot.live.as_mut().unwrap();
        let assets = live.application.assets(live.core.store(), desc.plan_hash)?;
        let plan = assets.entries[&desc.plan_hash].installed.verified();
        let rule = plan.rules.keys().next().unwrap();
        let relation = RelationKey {
            lineage: plan.header.lineage,
            relation: RelationId(rule.0),
        };
        let rows = live.core.store().read(|s| s.scan_relation(relation))?;
        assert_eq!(rows.len(), usize::from(issued));
        if let [row] = rows.as_slice() {
            assert_ne!(row.labels.existence, 0);
            assert_eq!(
                row.fields[&3],
                commonfabric_core_store::schema::Value::Int(row.labels.existence.into())
            );
            if intersecting {
                assert_eq!(
                    LabelStore::open(live.core.store())?.find_class(&joined),
                    Some(row.labels.existence)
                );
            }
            if reader.is_some() {
                super::demand::check_recomputed_sender(
                    live,
                    *id,
                    *rule,
                    row.id,
                    PrincipalId(key(viewer).did().digest()),
                )?;
                let audience = commonfabric_core_kernel::FactoredLabel::try_from(Label {
                    confidentiality: vec![vec![Atom::User(key(viewer).did().to_string())]],
                    ..Default::default()
                })?;
                assert_eq!(
                    LabelStore::open(live.core.store())?.find_class(&audience),
                    Some(row.labels.existence)
                );
            }
            assert_ne!(row.partition, 0);
            assert_eq!(row.issuer, Some(key(viewer).did().digest()));
            let after = live.core.store().read(|s| s.image_positions())?;
            assert_eq!(after.space_position, before.space_position);
            assert!(after.partitions.get(&row.partition) > before.partitions.get(&row.partition));
        }
        drop(turn);
        if issued {
            let mut reader = open().await;
            assert_eq!(
                titles(exchange(&mut reader, request.clone()).await),
                ["done"]
            );
        }
        if intersecting {
            // The second viewer can read both inputs through a different
            // audience. The connector sees exactly the same payload.
            let mut second = socket::open_kind(format!("{endpoint}/ws"), 2, ClientKind::Row)
                .await
                .0;
            assert_eq!(
                titles(exchange(&mut second, request.clone()).await),
                ["accepted"]
            );
            let mut turn = shared.turn(space).await.unwrap();
            turn.slot.update(|live| {
                live.drive_connectors(
                    &shared.policy,
                    &mut None,
                    std::task::Waker::noop(),
                    &mut None,
                    &mut None,
                )
            })?;
            let live = turn.slot.live.as_ref().unwrap();
            let rows = live.core.store().read(|s| s.scan_relation(relation))?;
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].fields[&2], rows[1].fields[&2]);
            assert_ne!(rows[0].fields[&3], rows[1].fields[&3]);
            assert!(rows.iter().any(|r| r.partition == 0 && r.issuer.is_none()));
            drop(turn);
            for (viewer, expected) in [(2, "second"), (1, "done")] {
                let mut reader =
                    socket::open_kind(format!("{endpoint}/ws"), viewer, ClientKind::Row)
                        .await
                        .0;
                assert_eq!(
                    titles(exchange(&mut reader, request.clone()).await),
                    [expected]
                );
            }
        }
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if matches!(check, Check::Sender) {
        use commonfabric_core_client::Edit;
        use commonfabric_core_kernel::Atom;
        use commonfabric_core_store::schema::Value as Stored;

        let rooms = r#"
import {handler, isUnavailable, members, myRole, pattern, type Default,
    type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Entry = {room:InstanceRef<{title:string}>};
type State = {rooms:Default<Entry[],[]>};
const add = handler<Entry,State>(({room},s)=>{s.rooms.push({room});});
export const Rooms = pattern((s:PatternState<State>)=>{
    const entry = s.rooms.at(0);
    return {
        add:add(s),
        role:entry===undefined ? "empty" : myRole(entry.room)==="sender" ? "sender" : "other",
        hidden:entry!==undefined && isUnavailable(entry.room.title) && isUnavailable(members(entry.room))
    };
});
"#;
        let book = install(&mut client, 20, rooms).await?;
        let add = parse_lenient(&format!("{book}/add"), None)?;
        let reply = client
            .call(
                &add,
                json!({"room":note.to_string()}),
                [30; 32],
                &mut |_| Ok(false),
            )
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
        for (base, role) in [(&book, Role::Writer), (&note, Role::Sender)] {
            admit(&mut client, base, role, 31 + role as u8).await?;
        }
        let mut viewer = connect(2, "viewer").await?;
        for (name, expected) in [
            ("role", Stored::Text(b"sender".to_vec())),
            ("hidden", Stored::Bool(true)),
        ] {
            let address = parse_lenient(&format!("{book}/{name}"), None)?;
            let read = viewer.read_labeled(&address, Default::default()).await?;
            let field = read
                .changes
                .values()
                .flatten()
                .find_map(|edit| match edit {
                    Edit::Update { fields, .. } => fields.values().flatten().next(),
                    _ => None,
                })
                .unwrap();
            assert_eq!(field.value, Some(expected), "{field:?}");
            if name == "role" {
                assert_eq!(
                    field.labels,
                    [Label {
                        confidentiality: vec![vec![Atom::User(key(2).did().to_string())]],
                        integrity: vec![],
                    }]
                );
            }
        }
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if matches!(check, Check::Call) {
        let board = r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State={n:Default<number,0>};
const add=handler<void,State>((_,s)=>{s.n+=1;});
export const Note=pattern((s:PatternState<State>)=>({add:add(s),title:`${s.n}`}));
"#;
        let board = install(&mut client, 30, board).await?;
        let code = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Verb, type Default, type PerSession, UI} from "@commonfabric/pattern-language";
interface State {card?:InstanceRef<{title:string}>; board:InstanceRef<{add:Verb<void>}>; note?:PerSession<string>}
const add=handler<void,Pick<State,"note"|"board">>((_,s)=>{s.note="Added";s.board.add();});
export const Page=pattern((s:PatternState<State>)=>({
[UI]: <div><p>{s.card?.title}</p><p>{s.note}</p><button onClick={add(s)}>Add</button></div>
}));
"#;
        let (page, lock) =
            install_bound(&mut client, 20, code, &[("card", &note), ("board", &board)]).await?;
        let Some(Entity::Row(instance)) = page.entity() else {
            panic!()
        };
        let id = space(&page)?;
        let reader = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
        let view = lock.views.active["entry#Page.[UI]"];
        let (mut reader, first) =
            socket::subscription(reader, id.to_vec(), instance.to_vec(), false, view).await;
        assert!(has_text(&first.rows, false, "Before"));
        let hash = client.describe_labeled(&page).await?.plan_hash;
        let press = event(id, *instance, lock.handlers.active["entry#add"], hash, 70);

        // The title changes, and its space stays in use.
        let Some(Entity::Row(title)) = note.entity() else {
            panic!()
        };
        let description = client.describe_labeled(&note).await?;
        let mut verbs = description.exports.iter();
        let rename = verbs.find(|export| export.name == "rename").unwrap();
        let leaf = space(&note)?;
        let rename = event(leaf, *title, rename.id, description.plan_hash, 60);
        let peer = {
            let page = shared.turn(id).await.unwrap();
            let subscribers = &page.slot.live.as_ref().unwrap().subscribers;
            let peer = subscribers.values().find_map(|s| s.peer.upgrade());
            peer.expect("a page that the directory delivers")
        };
        let mut leaf = shared.turn(leaf).await.unwrap();
        advance(&mut leaf, &shared, &peer, rename)?;

        let text =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let holds = |frame: &crate::protocol::FrameMessage, bytes: &[u8]| {
            let mut deltas = frame.deltas.iter();
            deltas.any(|d| d.delta.windows(bytes.len()).any(|w| w == bytes))
        };
        let bytes = crate::protocol::ClientMessage::Event(press.clone()).encode()?;
        let mut leaf = Some(leaf);
        let (mut answers, mut title) = (0, false);
        let settled = loop {
            reader.send(Message::Binary(bytes.clone().into())).await?;
            let answer = loop {
                let ServerMessage::Frame(frame) = socket::receive(&mut reader).await else {
                    panic!("Expected the outcome")
                };
                // Only a frame after the space is free shows that the title follows.
                title |= answers > 0 && holds(&frame, &text("After"));
                if !frame.replies.is_empty() {
                    break frame;
                }
            };
            if !matches!(answer.outcomes[0].kind, Outcome::Busy { .. }) {
                break answer;
            }
            assert!(!holds(&answer, &text("Added")), "{answer:?}");
            // The client sends the same event again once the space is free.
            answers += 1;
            leaf.take();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        assert!(answers > 0, "{settled:?}");
        assert!(title, "{settled:?}");
        assert!(
            matches!(settled.outcomes[0].kind, Outcome::Committed { .. }),
            "{settled:?}"
        );
        for bytes in [&press.client_event_id, &text("Added")] {
            assert!(holds(&settled, bytes), "{settled:?}");
        }
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if matches!(
        check,
        Check::Between
            | Check::Rule
            | Check::Fenced { .. }
            | Check::Closes { .. }
            | Check::Prompt { .. }
            | Check::Press { .. }
    ) {
        if matches!(check, Check::Rule) {
            use commonfabric_core_store::{members::Subject, schema::Role};
            // The rule stores the title in a public field.
            let mut turn = shared.turn(space(&note)?).await.unwrap();
            turn.slot.update(|mut live| {
                let mut store = live.core.into_store()?;
                store.set_member(Subject::Everyone, Some(Role::Reader))?;
                live.core =
                    commonfabric_core_exec::space_instance::SpaceInstance::open(store, false)?;
                Ok(live)
            })?;
        }
        if let Check::Prompt {
            private,
            admitted,
            reads,
        } = check
        {
            use commonfabric_core_store::{members::Subject, schema::Role};
            let mut code = r#"
import {pattern, generateText, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>{
    const answer=generateText({prompt:s.card.title});
    return {title:answer.result??answer.error??"Waiting"};
});
"#
            .to_string();
            if !reads {
                code = code
                    .replace("prompt:s.card.title", "prompt:\"Note alone\"")
                    .replace("title:answer", "title:s.card.title===\"\"?\"\":answer");
            }
            let (page, lock) = install_bound(&mut client, 20, &code, &[("card", &note)]).await?;
            let Some(Entity::Row(instance)) = page.entity() else {
                panic!()
            };
            let hash = client.describe_labeled(&page).await?.plan_hash;
            let recipient = match admitted {
                true => Recipient::Service,
                false => Recipient::Everyone,
            };
            shared.turn(space(&page)?).await?.slot.update(|mut live| {
                let mut store = live.core.into_store()?;
                store.set_member(Subject::Everyone, Some(Role::Reader))?;
                live.core =
                    commonfabric_core_exec::space_instance::SpaceInstance::open(store, false)?;
                if reads {
                    live.application.effects = Arc::new(model_registry(recipient)?);
                }
                Ok(live)
            })?;
            let requests = |live: &mut Live| -> HostResult<usize> {
                let assets = live.application.assets(live.core.store(), hash)?;
                let plan = assets.entries[&hash].installed.verified();
                let rule = plan.rules.keys().next().unwrap();
                let relation = RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(rule.0),
                };
                let rows = live.core.store().read(|s| s.scan_relation(relation))?;
                Ok(rows.len())
            };

            // This person may read the space of the page and not the note. They
            // get no page, and nothing is sent.
            let view = lock.views.active["entry#Page.title"];
            let subscribe = ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 42,
                space: space(&page)?.to_vec(),
                instance: instance.to_vec(),
                view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            });
            let mut other = socket::authenticate_url(format!("{endpoint}/ws"), 2).await;
            let first = exchange(&mut other, subscribe.encode()?).await;
            let ServerMessage::Refusal(refusal) = first else {
                panic!("{first:?}")
            };
            assert_eq!(refusal.reason, crate::protocol::Refusal::NotFound);
            shared.turn(space(&page)?).await?.slot.update(|live| {
                let mut live = live.activate_missing(&shared.policy)?;
                assert_eq!(requests(&mut live)?, 0);
                shared.finish_sources(&mut live)?;
                Ok(live)
            })?;
            drop(other);

            // Now only the label that the pattern declares can keep the title from
            // the service.
            shared.turn(space(&note)?).await?.slot.update(|mut live| {
                let mut store = live.core.into_store()?;
                store.set_member(Subject::Everyone, Some(Role::Reader))?;
                live.core =
                    commonfabric_core_exec::space_instance::SpaceInstance::open(store, false)?;
                Ok(live)
            })?;
            async fn answered(reader: &mut socket::Socket, text: &str) {
                let wait = std::time::Duration::from_secs(30);
                let update = async {
                    loop {
                        let ServerMessage::Frame(frame) = socket::receive(reader).await else {
                            panic!("Expected a new title")
                        };
                        if frame.deltas.iter().any(|d| has_text(&d.delta, true, text)) {
                            break;
                        }
                    }
                };
                tokio::time::timeout(wait, update).await.expect(text);
            }
            let reader = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
            let (mut reader, first) = socket::subscription(
                reader,
                space(&page)?.to_vec(),
                instance.to_vec(),
                false,
                view,
            )
            .await;
            // The answer can arrive before the page has its first rows.
            let expected = if admitted { "done" } else { "Denied" };
            if reads && !has_text(&first.rows, false, expected) {
                answered(&mut reader, expected).await;
            }
            if private {
                let mut turn = shared.turn(space(&page)?).await.unwrap();
                let live = turn.slot.live.as_mut().unwrap();
                assert_eq!(requests(live)?, usize::from(admitted));
                drop(turn);
                stop.cancel();
                server.await??;
                return Ok(());
            }

            let mut consumer = shared.turn(space(&page)?).await.unwrap();
            let rename = parse_lenient(&format!("{note}/rename"), None)?;
            let reply = client
                .call(&rename, json!({}), [60; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(reply["status"], "committed", "{reply}");
            // The page reads the new title and asks again, or asks for the first
            // time. Then the title that the page has kept is lost, and another
            // user takes its space.
            let leaf = space(&note)?;
            let source = shared.turn(leaf).await.unwrap();
            let mut held = None;
            consumer.slot.update(|mut live| {
                live.notes.sources.get_mut().insert(leaf, source);
                if !reads {
                    live.application.effects = Arc::new(model_registry(recipient)?);
                }
                let mut live = live.refresh_home([leaf].into(), &shared.policy)?;
                held = live.notes.sources.get_mut().remove(&leaf);
                shared.finish_sources(&mut live)?;
                live.notes.foreign.get_mut().clear();
                Ok(live)
            })?;
            assert!(held.is_some());
            consumer.slot.update(|live| {
                let mut live = live.activate_missing(&shared.policy)?;
                assert_eq!(live.held_demand().is_some(), reads);
                assert_eq!(requests(&mut live)?, 1);
                shared.finish_sources(&mut live)?;
                Ok(live)
            })?;
            drop(held);
            shared.deliver(consumer);
            let (answer, count) = if reads { ("renamed", 2) } else { ("done", 1) };
            answered(&mut reader, answer).await;
            let mut turn = shared.turn(space(&page)?).await.unwrap();
            assert_eq!(requests(turn.slot.live.as_mut().unwrap())?, count);
            drop(turn);
            stop.cancel();
            server.await??;
            return Ok(());
        }
        if let Check::Press { rule } = check {
            use commonfabric_core_exec::{Datum, client as browser};
            use commonfabric_core_kernel::LabelDictionary;

            // The directory delivers a page that reads an optional reference. The
            // queue of the space would deliver one that reads a required one.
            let mut code = r#"
import {pattern, handler, once, type PatternState, type InstanceRef, type Default, type PerSession, UI} from "@commonfabric/pattern-language";
interface State {card?:InstanceRef<{title:string}>; rows:Default<{name:string}[],[]>; kept:Default<string,"">; count?:PerSession<string>}
const keep=handler<void,Pick<State,"kept"|"count">>((_,s)=>{s.kept=`Kept ${s.count??"nothing"}`;});
const tally=handler<void,Pick<State,"rows"|"count">>((_,s)=>{s.count=`${s.rows.length} rows`;});
export const Page=pattern((s:PatternState<State>)=>({
    [UI]: <div><p>{s.card?.title}</p><p>{s.count}</p><p>{s.kept}</p>
        <button onClick={tally(s)}>Tally</button><button onClick={keep(s)}>Keep</button></div>
}));
"#
            .to_string();
            if rule {
                code = code
                    .replace("s.count=", "s.rows.push({name:\"Milk\"});s.count=")
                    .replace("kept:Default", "marks:Default<{n:number}[],[]>; seen?:PerSession<number>; kept:Default")
                    .replace(
                        "export const",
                        "const mark=handler<{n:number},Pick<State,\"marks\"|\"seen\">>(({n},s)=>{s.marks.push({n:s.seen??n});s.seen=n;});\nexport const",
                    )
                    .replace(
                        "    [UI]:",
                        "    title:s.card?.title,mark:mark(s),marked:once(mark(s),s.rows.length>0?{n:s.rows.length}:undefined,`${s.rows.length}`).pending,\n    [UI]:",
                    )
                    // The view shows nothing of another space, so the rows of the
                    // rule go out as soon as it has run.
                    .replace("<p>{s.card?.title}</p>", "<p>{`${s.marks.length} marks`}</p>");
            }
            let (page, lock) = install_bound(&mut client, 20, &code, &[("card", &note)]).await?;
            let Some(Entity::Row(instance)) = page.entity() else {
                panic!()
            };
            let id = space(&page)?;
            let reader = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
            let (mut reader, first) = socket::subscription(
                reader,
                id.to_vec(),
                instance.to_vec(),
                false,
                lock.views.active["entry#Page.[UI]"],
            )
            .await;
            assert!(rule || has_text(&first.rows, false, "Before"));
            let hash = client.describe_labeled(&page).await?.plan_hash;
            let press = event(id, *instance, lock.handlers.active["entry#tally"], hash, 70);
            let mut consumer = shared.turn(id).await.unwrap();
            let subscribers = &consumer.slot.live.as_ref().unwrap().subscribers;
            let peer = subscribers.values().find_map(|s| s.peer.upgrade());
            let peer = peer.expect("a page that the directory delivers");

            let text = |text: &str| -> Vec<u8> {
                text.encode_utf16().flat_map(u16::to_le_bytes).collect()
            };
            let holds = |delta: &[u8], bytes: &[u8]| delta.windows(bytes.len()).any(|w| w == bytes);
            if rule {
                drop(consumer);
                let bytes = crate::protocol::ClientMessage::Event(press.clone()).encode()?;
                reader.send(Message::Binary(bytes.into())).await?;
                let mut before = false;
                loop {
                    let ServerMessage::Frame(frame) = socket::receive(&mut reader).await else {
                        panic!("Expected the outcome")
                    };
                    let left = |bytes: &[u8]| frame.deltas.iter().any(|d| holds(&d.delta, bytes));
                    let settled = !frame.replies.is_empty();
                    assert_eq!(left(&press.client_event_id), settled, "{frame:?}");
                    if settled {
                        assert!(before, "The rule did not come first");
                        assert!(left(&text("1 rows")));
                        break;
                    }
                    let mut deltas = frame.deltas.iter();
                    before |= deltas.any(|d| has_text(&d.delta, true, "1 marks"));
                }
                stop.cancel();
                server.await??;
                return Ok(());
            }

            let leaf = space(&note)?;
            let Some(Entity::Row(title)) = note.entity() else {
                panic!()
            };
            let description = client.describe_labeled(&note).await?;
            let mut verbs = description.exports.iter();
            let rename = verbs.find(|export| export.name == "rename").unwrap();
            let mut rename = Some(event(leaf, *title, rename.id, description.plan_hash, 60));
            let mut held = None;
            // Run the presses here, so that nothing else runs in the space of the
            // page meanwhile.
            let mut run = |message: &crate::protocol::EventMessage| {
                consumer.slot.update(|mut live| {
                    use crate::directory::routing::Publication;
                    let source = held.take().map(|turn| (leaf, turn));
                    live.notes.sources.get_mut().extend(source);
                    let effects = live.application.effects.clone();
                    let (mut live, kind, publication) =
                        live.application_event(&peer, message, &shared.policy, &effects, None)?;
                    // The title changes before the page gets the first outcome, and
                    // its space is in use again. The page has to wait for the title.
                    if let Some(rename) = rename.take() {
                        shared.finish_sources(&mut live)?;
                        advance_source(&live.application, &peer, rename)?;
                        held = shared.available(leaf).ok();
                        assert!(held.is_some());
                    }
                    let reply = crate::protocol::EventOutcome {
                        client_event_id: message.client_event_id.clone(),
                        kind: kind.expect("an outcome"),
                    };
                    live.release_frames(
                        [(&*peer, reply)],
                        Default::default(),
                        publication.is_some(),
                        None,
                        publication.unwrap_or(Publication::Private),
                    )?;
                    shared.finish_sources(&mut live)?;
                    Ok(live)
                })
            };
            run(&press)?;
            let ServerMessage::Frame(settled) = socket::receive(&mut reader).await else {
                panic!("Expected the outcome")
            };
            assert_eq!(settled.replies.len(), 1);
            let [delta] = &settled.deltas[..] else {
                panic!("Expected what the press left: {settled:?}")
            };
            assert!(holds(&delta.delta, &press.client_event_id));
            assert!(holds(&delta.delta, &text("0 rows")));
            assert!(!holds(&delta.delta, &text("After")));
            // It has no policy, which would repeat the rows of embedded pages.
            assert!(settled.dictionaries.identifiers.is_empty());

            // The next press sends that value under the tab's own row, while
            // the rows of the page still wait, and its handler stores it.
            let relation = RelationId(lock.relations.active["entry#Page/PerSession"]);
            let field = FieldId(lock.fields[&relation.0].active["count"]);
            let partition = crate::exec_core::partition(PrincipalId(key(1).did().digest()));
            let row = browser::session_key(*instance, relation, partition);
            let plan = PlanHash(press.plan.unwrap());
            let mut next = socket::browser_event(&reader, 0, plan, &[71; 32]);
            next.space = id.to_vec();
            next.handler = HandlerId(lock.handlers.active["entry#keep"]);
            next.arguments.clear();
            let count = Value::Text("0 rows".into());
            let count = Datum::new(count, LabelDictionary::new().public());
            next.session_values.fields.insert((row, field), count);
            let bytes = commonfabric_core_abi::Core::encode_event(&next).unwrap();
            let ClientMessage::Event(next) = ClientMessage::decode(&bytes)? else {
                panic!("Expected an event")
            };
            run(&next)?;
            let ServerMessage::Frame(settled) = socket::receive(&mut reader).await else {
                panic!("Expected the outcome")
            };
            assert_eq!(settled.replies.len(), 1);
            let crate::protocol::Outcome::Receipt(receipt) = &settled.replies[0].kind else {
                panic!("Expected a receipt: {settled:?}")
            };
            let disposition = &receipt.disposition;
            assert!(
                matches!(
                    disposition,
                    crate::protocol::call::Disposition::Committed { .. }
                ),
                "{disposition:?}"
            );

            drop(consumer);
            shared.invalidate_from(leaf, None)?;
            // The rows can come with the second outcome.
            let mut missing = vec!["After", "Kept 0 rows"];
            let mut update = settled;
            loop {
                let shows = |text: &str| {
                    let mut deltas = update.deltas.iter();
                    deltas.any(|delta| has_text(&delta.delta, true, text))
                };
                missing.retain(|text| !shows(text));
                if missing.is_empty() {
                    break;
                }
                let ServerMessage::Frame(next) = socket::receive(&mut reader).await else {
                    panic!("Expected the page")
                };
                update = next;
            }
            stop.cancel();
            server.await??;
            return Ok(());
        }

        let (between, _) = install_bound(
            &mut client,
            20,
            match check {
                Check::Rule => {
                    r#"
import {pattern, handler, once, type PatternState, type InstanceRef, type Default} from "@commonfabric/pattern-language";
interface State {card?:InstanceRef<{title:string}>; saved:Default<string,"">}
const save=handler<{text:string},State>(({text},s)=>{s.saved=text;});
export const Page=pattern((s:PatternState<State>)=>{
    const {card}=s;
    const send=save(s);
    const title=card===undefined?"":card.title;
    return {title:s.saved, send, saving:once(send,title!==""?{text:title}:undefined,`${title}`).pending};
});
"#
                }
                Check::Fenced {
                    middle: Middle::Fallback,
                    ..
                } => {
                    r#"
import {pattern, isUnavailable, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    title:isUnavailable(s.card.title)?"Nothing here":s.card.title+" here"
}));
"#
                }
                _ => {
                    r#"
import {pattern, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    title:s.card.title+" here"
}));
"#
                }
            },
            &[("card", &note)],
        )
        .await?;
        let mut code = r#"
import {pattern, handler, type Default, type PatternState, type InstanceRef, UI} from "@commonfabric/pattern-language";
type State={card:InstanceRef<{title:string}>; own:Default<string,"Own">};
const change=handler<void,Pick<State,"own">>((_,s)=>{s.own="Changed";});
export const Page=pattern((s:PatternState<State>)=>({
    change:change(s),
    [UI]: <section><p>{s.own}</p><p>{s.card.title}</p></section>
}));
"#
        .to_string();
        if matches!(check, Check::Fenced { optional: true, .. }) {
            code = code.replace("{card:", "{card?:").replace("card.", "card?.");
        }
        let direct = matches!(
            check,
            Check::Fenced {
                middle: Middle::None,
                ..
            } | Check::Closes { direct: true, .. }
        );
        // A list of the closed space is missing alone too (VIEW-79).
        let lists = direct && !matches!(check, Check::Fenced { optional: true, .. });
        if lists {
            code = code
                .replace("{title:string}", "{title:string;names:string[]}")
                .replace(
                    "</section>",
                    "<ul>{s.card.names.map(name=><li>{name}</li>)}</ul></section>",
                );
        }
        let missing: &[_] = if lists {
            &[UnavailableReason::Syncing]
        } else {
            &[]
        };
        let card = if direct { &note } else { &between };
        let (page, lock) = install_bound(&mut client, 40, &code, &[("card", card)]).await?;
        let Some(Entity::Row(instance)) = page.entity() else {
            panic!()
        };
        if matches!(check, Check::Rule) {
            // The first commit after the one that made the instance runs its rule.
            let send = parse_lenient(&format!("{between}/send"), None)?;
            let reply = client
                .call(&send, json!({"text": "Before"}), [59; 32], &mut |_| {
                    Ok(false)
                })
                .await?;
            assert_eq!(reply["status"], "committed", "{reply}");
        }
        let leaf = space(&note)?;
        if matches!(check, Check::Fenced { .. }) {
            // It would open again on its own after a moment.
            let hold = std::sync::atomic::Ordering::Relaxed;
            shared.hold_fences.store(true, hold);
            let mut turn = shared.turn(leaf).await.unwrap();
            turn.slot.fence(&std::fmt::Error);
        }
        let reader = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
        let (mut reader, first) = socket::subscription(
            reader,
            space(&page)?.to_vec(),
            instance.to_vec(),
            false,
            lock.views.active["entry#Page.[UI]"],
        )
        .await;
        if let Check::Closes { fenced, .. } = check {
            // Other tests use this function too, and its frame is large already.
            Box::pin(closes(
                &shared,
                (&mut client, &mut reader),
                (&page, &first),
                &note,
                (fenced, direct),
            ))
            .await?;
            stop.cancel();
            server.await??;
            return Ok(());
        }
        let rename = parse_lenient(&format!("{note}/rename"), None)?;
        if matches!(check, Check::Rule) {
            assert!(has_text(&first.rows, false, "Before"));
            // The rule runs after the wave of the new title has reached the page.
            let all = shared.rule_runs.available_permits() as u32;
            let permits = shared.rule_runs.acquire_many(all).await?;
            let reply = client
                .call(&rename, json!({}), [60; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(reply["status"], "committed", "{reply}");
            drop(shared.turn(space(&note)?).await.unwrap());
            drop(permits);
            loop {
                let ServerMessage::Frame(update) = socket::receive(&mut reader).await else {
                    panic!("Expected the renamed title")
                };
                let mut deltas = update.deltas.iter();
                if deltas.any(|delta| has_text(&delta.delta, true, "After")) {
                    break;
                }
            }
            stop.cancel();
            server.await??;
            return Ok(());
        }
        if let Check::Fenced { middle, .. } = check {
            assert!(has_text(&first.rows, false, "Own"));
            if middle == Middle::Fallback {
                assert!(has_text(&first.rows, false, "Nothing here"));
            } else {
                assert_eq!(reasons(&first.rows, false), [UnavailableReason::Syncing]);
            }
            assert_eq!(list_reasons(&first.rows), missing);
            // A single read ends with the same page. It is not told to try again.
            let read = SubscribeMessage {
                sub_id: 1,
                request_id: 41,
                space: space(&page)?.to_vec(),
                instance: instance.to_vec(),
                view: lock.views.active["entry#Page.[UI]"],
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            }
            .encode_read(&ReadOptions {
                once: true,
                ..Default::default()
            })?;
            let mut single = socket::authenticate_url(format!("{endpoint}/ws"), 1).await;
            let ServerMessage::First(single) = exchange(&mut single, read).await else {
                panic!("Expected the page")
            };
            assert!(has_text(&single.rows, false, "Own"));
            assert_eq!(reasons(&single.rows, false), reasons(&first.rows, false));
            assert_eq!(list_reasons(&single.rows), missing);
            // Without a watcher the test would wait for a frame that never comes.
            drop(shared.turn(space(&page)?).await.unwrap());
            assert!(shared.watchers.lock().unwrap().contains_key(&leaf));
            shared.reopen_fenced(shared.turn(leaf).await.unwrap());
            let expected = if direct { "Before" } else { "Before here" };
            // The list has one row, which shows the title again.
            let expected = vec![expected; 1 + missing.len()];
            let title = async {
                let mut shown = vec![];
                while shown.len() < expected.len() {
                    let ServerMessage::Frame(update) = socket::receive(&mut reader).await else {
                        panic!("Expected the title")
                    };
                    for delta in &update.deltas {
                        shown.extend(texts(&delta.delta, true));
                    }
                    shown.retain(|text| text == expected[0]);
                }
                assert_eq!(shown, expected);
            };
            tokio::time::timeout(std::time::Duration::from_secs(30), title).await?;
            stop.cancel();
            server.await??;
            return Ok(());
        }
        assert!(has_text(&first.rows, false, "Before here"));

        let held = shared.turn(space(&between)?).await.unwrap();
        let mut consumer = shared.turn(space(&page)?).await.unwrap();
        let reply = client
            .call(&rename, json!({}), [60; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
        // Run the refresh here, so it meets the busy space every time.
        let source = shared.turn(leaf).await.unwrap();
        consumer.slot.update(|mut live| {
            live.notes.sources.get_mut().insert(leaf, source);
            let mut live = live.refresh_home([leaf].into(), &shared.policy)?;
            shared.finish_sources(&mut live)?;
            Ok(live)
        })?;
        drop(consumer);
        drop(held);
        let ServerMessage::Frame(update) = socket::receive(&mut reader).await else {
            panic!("Expected the renamed title")
        };
        assert_eq!(update.deltas.len(), 1);
        assert!(has_text(&update.deltas[0].delta, true, "After here"));
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if matches!(check, Check::Freshness { .. }) {
        let mut turn = shared.turn(space(&note)?).await.unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        live.application.effects = Arc::new(model_registry(Recipient::Service)?);
    }
    let diamond = matches!(check, Check::Diamond | Check::Wave);
    let triangle = matches!(check, Check::Triangle);
    let mut replacement = install(
        &mut client,
        14,
        if diamond {
            r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State={name:Default<string,"Before">};
const rename=handler<void,State>((_,s)=>{s.name="After";});
export const Note=pattern((s:PatternState<State>)=>({rename:rename(s),title:s.name}));
"#
        } else if triangle {
            SHELF
        } else {
            include_str!("../../../../../../patterns/system/loom/note.tsx")
        },
    )
    .await?;
    if triangle {
        // Both shelves can be the leaf. Make the first handle in composition
        // order point to the second, regardless of the generated space IDs.
        let handle = |address: &Address| {
            let Some(Entity::Row(id)) = address.entity() else {
                panic!()
            };
            commonfabric_core_store::instances::ExternalInstance {
                space: space(address).unwrap(),
                instance: Id::from_bytes(*id),
            }
            .handle()
        };
        if handle(&replacement) < handle(&note) {
            std::mem::swap(&mut note, &mut replacement);
        }
    }
    let mut providers = vec![note.clone()];
    if diamond {
        providers.push(install(&mut client, 17, provider).await?);
    }
    if matches!(
        check,
        Check::Transitive | Check::Diamond | Check::Wave | Check::Triangle
    ) {
        for (i, shelf) in providers.iter().enumerate() {
            let append = parse_lenient(&format!("{shelf}/append"), None)?;
            let args = json!({"piece":replacement.to_string()});
            let reply = client
                .call(&append, args, [29 - i as u8; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(reply["status"], "committed", "{reply}");
        }
    }
    if triangle {
        providers.push(replacement.clone());
    }
    let book = install(
        &mut client,
        20,
        r#"
import {pattern, handler, isUnavailable, type PatternState, type InstanceRef,
    type Default} from "@commonfabric/pattern-language";
type Entry = {piece:InstanceRef<{title:string}>};
type State = {entries:Default<Entry[], []>};
const append = handler<Entry, State>(({piece},s)=>{s.entries.push({piece});});
const duplicate = handler<void,State>((_,s)=>{
    const first=s.entries.at(0);
    if(first!==undefined) s.entries.push({piece:first.piece});
});
const retarget = handler<Entry, State>(({piece},s)=>{
    const first=s.entries.at(0);
    if(first!==undefined) first.piece=piece;
});
export const Book = pattern((s:PatternState<State>)=>({
    append:append(s), retarget:retarget(s), duplicate:duplicate(s),
    headings:s.entries.map(row=>row.piece.title),
    available:s.entries.map(row=>isUnavailable(row.piece.title) ? "unavailable" : row.piece.title)
}));
"#,
    )
    .await?;
    let append = parse_lenient(&format!("{book}/append"), None)?;
    for (i, provider) in providers.iter().enumerate() {
        let args = json!({"piece":provider.to_string()});
        let reply = client
            .call(&append, args, [30 + i as u8; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let description = client.describe_labeled(&book).await?;
    let view = |name| {
        description
            .exports
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .id
    };
    let Some(Entity::Row(instance)) = book.entity() else {
        panic!()
    };
    let mut socket = socket::open_kind(format!("{endpoint}/ws"), 1, ClientKind::Row)
        .await
        .0;
    let subscribe = |name, once, sub_id| {
        SubscribeMessage {
            sub_id,
            request_id: 41,
            space: space(&book).unwrap().to_vec(),
            instance: instance.to_vec(),
            view: view(name),
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
        .encode_read(&ReadOptions {
            once,
            ..Default::default()
        })
        .unwrap()
    };
    let window = ClientMessage::Window(WindowMessage {
        sub_id: 1,
        request_id: 42,
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
    })
    .encode()?;
    fn event(
        space: Space,
        instance: Space,
        handler: u32,
        plan: PlanHash,
        nonce: u8,
    ) -> crate::protocol::EventMessage {
        crate::protocol::EventMessage {
            space: space.to_vec(),
            instance: instance.to_vec(),
            handler,
            client_event_id: vec![nonce; 32],
            plan: Some(plan.0),
            created_at_ms: now() as f64,
            arguments: commonfabric_core_protocol::argument::encode_arguments(&Default::default())
                .unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        }
    }

    /// The space of `note` closes and opens again while a page shows its title.
    async fn closes(
        shared: &Arc<super::super::Shared>,
        (client, reader): (&mut Client, &mut socket::Socket),
        (page, first): (&Address, &crate::protocol::FirstMessage),
        note: &Address,
        (fenced, direct): (bool, bool),
    ) -> HostResult<()> {
        let leaf = space(note)?;
        let title = if direct { "Before" } else { "Before here" };
        let mut shown = texts(&first.rows, false);
        shown.retain(|text| text != "Own");
        assert_eq!(shown, vec![title; shown.len()]);
        assert!(!shown.is_empty());
        // It would open again on its own after a moment.
        let hold = std::sync::atomic::Ordering::Relaxed;
        shared.hold_fences.store(true, hold);
        let mut closed = Some(shared.turn(leaf).await.unwrap());
        if fenced {
            closed.take().unwrap().slot.fence(&std::fmt::Error);
        }
        // Waits until the page shows `expected`, and returns the gaps on the way.
        let until = async |reader: &mut _, expected: &str| {
            let mut gaps = vec![];
            loop {
                let ServerMessage::Frame(update) = socket::receive(reader).await else {
                    panic!("Expected {expected}")
                };
                for delta in &update.deltas {
                    gaps.extend(reasons(&delta.delta, true));
                }
                let mut deltas = update.deltas.iter();
                if deltas.any(|delta| has_text(&delta.delta, true, expected)) {
                    return gaps;
                }
            }
        };
        let limit = std::time::Duration::from_secs(30);
        let change = parse_lenient(&format!("{page}/change"), None)?;
        client.set_busy_retry(None);
        let reply = client
            .call(&change, json!({}), [77; 32], &mut |_| Ok(false))
            .await?;
        client.set_busy_retry(Some(BusyRetry::default()));
        if fenced {
            assert_eq!(reply["status"], "committed", "{reply}");
            let gaps = tokio::time::timeout(limit, until(reader, "Changed")).await?;
            assert!(!gaps.is_empty());
            assert_eq!(gaps, vec![UnavailableReason::Syncing; gaps.len()]);
            shared.reopen_fenced(shared.turn(leaf).await.unwrap());
            let gaps = tokio::time::timeout(limit, until(reader, title)).await?;
            assert_eq!(gaps, []);
        } else {
            // The press waits for the space. The page does not lose the title.
            assert_eq!(reply["status"], "busy", "{reply}");
            drop(closed);
            let reply = client.replay([77; 32]).await?;
            assert_eq!(reply["status"], "committed", "{reply}");
            let gaps = tokio::time::timeout(limit, until(reader, "Changed")).await?;
            assert_eq!(gaps, []);
        }
        Ok(())
    }

    async fn exchange(socket: &mut socket::Socket, bytes: Vec<u8>) -> ServerMessage {
        socket.send(Message::Binary(bytes.into())).await.unwrap();
        socket::receive(socket).await
    }

    /// Sends an event once. A refresh of a live subscription can precede the
    /// frame that answers it.
    async fn answer(socket: &mut socket::Socket, event: &ClientMessage) -> FrameMessage {
        let mut reply = exchange(socket, event.encode().unwrap()).await;
        loop {
            let ServerMessage::Frame(frame) = reply else {
                panic!("{reply:?}")
            };
            if !frame.outcomes.is_empty() {
                return frame;
            }
            reply = socket::receive(socket).await;
        }
    }

    /// Sends an event as a client does, again for as long as it is `busy`.
    async fn settle(socket: &mut socket::Socket, event: &ClientMessage) -> FrameMessage {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let frame = answer(socket, event).await;
            let Outcome::Busy { retry_after_ms } = frame.outcomes[0].kind else {
                return frame;
            };
            assert!(tokio::time::Instant::now() < deadline, "still busy");
            tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
        }
    }

    fn has_text(rows: &[u8], delta: bool, text: &str) -> bool {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        let expected = commonfabric_core_store::schema::Value::text(&text.into());
        decode_projection(rows, delta)
            .unwrap()
            .values()
            .flatten()
            .filter_map(|edit| match edit {
                Edit::Update { fields, .. } => Some(fields),
                _ => None,
            })
            .flat_map(|fields| fields.values().flatten())
            .any(|field| field.value.as_ref() == Some(&expected))
    }

    fn texts(rows: &[u8], delta: bool) -> Vec<String> {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        use commonfabric_core_store::schema::Value;
        let changes = decode_projection(rows, delta).unwrap();
        let updates = changes.values().flatten().filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields),
            _ => None,
        });
        let fields = updates.flat_map(|fields| fields.values().flatten());
        let texts = fields.filter_map(|field| match &field.value {
            Some(Value::Text(bytes)) => String::from_utf8(bytes.clone()).ok(),
            _ => None,
        });
        texts.collect()
    }

    /// Why each list of the page that is not available is missing.
    fn list_reasons(rows: &[u8]) -> Vec<UnavailableReason> {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        let changes = decode_projection(rows, false).unwrap();
        let edits = changes.into_values().flatten();
        edits
            .filter_map(|edit| match edit {
                Edit::Reason(reason) => reason,
                _ => None,
            })
            .collect()
    }

    /// Why each value of the page that is not available is missing.
    fn reasons(rows: &[u8], delta: bool) -> Vec<UnavailableReason> {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        let changes = decode_projection(rows, delta).unwrap();
        let updates = changes.values().flatten().filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields),
            _ => None,
        });
        let fields = updates.flat_map(|fields| fields.values().flatten());
        fields.filter_map(|field| field.reason).collect()
    }

    fn titles(reply: ServerMessage) -> Vec<String> {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        use commonfabric_core_store::schema::Value;

        let ServerMessage::First(first) = reply else {
            panic!("{reply:?}")
        };
        let changes = decode_projection(&first.rows, false).unwrap();
        changes
            .values()
            .flatten()
            .filter_map(|edit| match edit {
                Edit::Update { fields, .. } => Some(fields),
                _ => None,
            })
            .flat_map(|fields| fields.values().flatten())
            .map(|field| match &field.value {
                Some(Value::Text(bytes)) => String::from_utf8(bytes.clone()).unwrap(),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    if matches!(check, Check::Wave) {
        let passive = install(&mut client, 61, SHELF).await?;
        let parked = space(&passive)?;
        let append = parse_lenient(&format!("{passive}/append"), None)?;
        let reply = client
            .call(
                &append,
                json!({"piece":replacement.to_string()}),
                [64; 32],
                &mut |_| Ok(false),
            )
            .await?;
        assert_eq!(reply["status"], "committed");
        let Some(Entity::Row(target)) = passive.entity() else {
            panic!()
        };
        let slot = client
            .describe_labeled(&passive)
            .await?
            .exports
            .into_iter()
            .find(|e| e.name == "title")
            .unwrap()
            .id;
        let request = SubscribeMessage {
            sub_id: 5,
            request_id: 50,
            space: parked.to_vec(),
            instance: target.to_vec(),
            view: slot,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let mut branches = Vec::new();
        for shelf in &providers {
            let Some(Entity::Row(instance)) = shelf.entity() else {
                panic!()
            };
            let mut branch = socket::open_kind(format!("{endpoint}/ws"), 1, ClientKind::Row)
                .await
                .0;
            let mut mount = request.clone();
            mount.space = space(shelf)?.to_vec();
            mount.instance = instance.to_vec();
            mount.view = client
                .describe_labeled(shelf)
                .await?
                .exports
                .into_iter()
                .find(|e| e.name == "title")
                .unwrap()
                .id;
            assert_eq!(
                titles(exchange(&mut branch, ClientMessage::Subscribe(mount).encode()?).await),
                ["Before"]
            );
            branches.push(branch);
        }
        assert_eq!(
            titles(exchange(&mut socket, ClientMessage::Subscribe(request).encode()?).await),
            ["Before"]
        );
        socket
            .send(Message::Binary(
                ClientMessage::Unsubscribe(crate::protocol::UnsubscribeMessage { sub_id: 5 })
                    .encode()?
                    .into(),
            ))
            .await?;
        let first = exchange(&mut socket, subscribe("headings", false, 1)).await;
        assert_eq!(titles(first), ["Before", "Before"]);
        let leaf = space(&replacement)?;
        let join = space(&book)?;
        assert!(
            shared.watchers.lock().unwrap()[&leaf]
                .keys()
                .any(|(id, _)| *id == join)
        );
        for shelf in &providers {
            let id = space(shelf)?;
            let watches = shared.watchers.lock().unwrap();
            assert!(watches[&leaf].keys().any(|(space, _)| *space == id));
            assert!(watches[&id].keys().any(|(space, _)| *space == join));
        }
        let mut inactive = shared.turn(parked).await.unwrap();
        assert!(inactive.slot.park_idle(
            std::time::Duration::ZERO,
            &shared.catalog,
            &shared.homes,
            parked
        )?);
        drop(inactive);
        assert!(!shared.catalog.parked_wakes(leaf)?.contains(&parked));
        let rename = parse_lenient(&format!("{replacement}/rename"), None)?;
        let reply = client
            .call(&rename, json!({}), [57; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
        let ServerMessage::Frame(update) = socket::receive(&mut socket).await else {
            panic!("Expected joined update")
        };
        assert_eq!(update.deltas.len(), 1);
        let edits =
            commonfabric_core_protocol::payload::decode_projection(&update.deltas[0].delta, true)
                .unwrap();
        let shown = edits
            .values()
            .flatten()
            .filter_map(|e| match e {
                commonfabric_core_protocol::payload::Edit::Update { fields, .. } => Some(fields),
                _ => None,
            })
            .flat_map(|f| f.values().flatten())
            .filter(|v| {
                v.value
                    == Some(commonfabric_core_store::schema::Value::text(
                        &"After".into(),
                    ))
            })
            .count();
        assert_eq!(shown, 2);
        for branch in &mut branches {
            let ServerMessage::Frame(frame) = socket::receive(branch).await else {
                panic!("Missing intermediate update")
            };
            assert_eq!(frame.deltas.len(), 1);
        }
        assert!(shared.turn(parked).await.unwrap().slot.live.is_none());
        stop.cancel();
        server.await??;
        return Ok(());
    }
    if triangle {
        let shelf = space(&note)?;
        let leaf = space(&replacement)?;
        let first = exchange(&mut socket, subscribe("headings", false, 1)).await;
        assert_eq!(titles(first), ["Empty", "Empty"]);
        let mut consumer = shared.turn(space(&book)?).await.unwrap();
        let mut turns = BTreeMap::new();
        for source in [shelf, leaf] {
            let mut turn = shared.turn(source).await.unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            live.notes.foreign.get_mut().clear();
            turns.insert(source, turn);
        }
        // Run one refresh synchronously so a deferred read fails here
        // before the directory can schedule another attempt.
        consumer.slot.update(|mut live| {
            live.notes.foreign.get_mut().clear();
            *live.notes.sources.get_mut() = turns;
            let mut live = live.refresh_home([shelf].into(), &shared.policy)?;
            assert!(live.notes.busy_sources.get_mut().is_empty());
            assert_eq!(live.notes.observed.get_mut().len(), 2);
            assert!(live.notes.sources.get_mut().contains_key(&leaf));
            shared.finish_sources(&mut live)?;
            Ok(live)
        })?;
        drop(consumer);
        let held = [
            shared.turn(shelf).await.unwrap(),
            shared.turn(leaf).await.unwrap(),
        ];
        let warm = exchange(&mut socket, subscribe("headings", true, 2)).await;
        assert_eq!(titles(warm), ["Empty", "Empty"]);
        drop(held);
        // A provider that another turn holds is busy, not missing. The same
        // event creates the instance once the provider is free.
        let (create, saved) = save_source(
            &mut client,
            false,
            60,
            r#"
import {pattern, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{piece:InstanceRef<{title:string}>}>)=>({title:s.piece.title}));
export default Page;
"#,
        )
        .await?;
        let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
        let input = lock.exports.active["input:entry#Page.piece"].to_string();
        let args = json!({
            "lineage": saved["lineage"], "bindings": {(input): note.to_string()}, "root": false
        });
        let held = shared.turn(shelf).await.unwrap();
        client.set_busy_retry(None);
        let reply = client
            .call(&create, args, [63; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(reply["status"], "busy", "{reply}");
        drop(held);
        client.set_busy_retry(Some(BusyRetry::default()));
        let reply = client.replay([63; 32]).await?;
        assert_eq!(reply["status"], "committed", "{reply}");
        // XSPACE-59. An edge back into a space of the path is cut, with the
        // shelf's exports prepared or not. This view stays open when it is.
        let guarded = exchange(&mut socket, subscribe("available", false, 3)).await;
        assert_eq!(titles(guarded), ["Empty", "Empty"]);
        let mut consumer = shared.turn(space(&book)?).await.unwrap();
        consumer.slot.update(|mut live| {
            for (path, warm, cut) in [
                (vec![[1; 32]], true, vec![]),
                (vec![leaf], true, vec![leaf]),
                (vec![leaf], false, vec![leaf]),
                (vec![[1; 32]], true, vec![]),
            ] {
                if !warm {
                    live.notes.foreign.get_mut().clear();
                }
                live.notes.held.replace(path.clone());
                live = live.refresh_home([shelf].into(), &shared.policy)?;
                let cuts = live.notes.cuts.take();
                assert_eq!(Vec::from_iter(cuts), cut, "{path:?} {warm}");
                assert!(live.notes.observed.get_mut().contains_key(&shelf));
                shared.finish_sources(&mut live)?;
            }
            live.notes.held.take();
            Ok(live)
        })?;
        drop(consumer);
        stop.cancel();
        server.await??;
        return Ok(());
    }

    let busy = |reply, sub_id, request_id| {
        let ServerMessage::Refusal(m) = reply else {
            panic!("{reply:?}")
        };
        assert_eq!((m.sub_id, m.request_id), (sub_id, request_id));
        assert_eq!(
            m.reason,
            Refusal::Busy {
                retry_after_ms: crate::queue::Limits::default().retry_after_ms,
            }
        );
    };
    if let Check::Freshness { end, margin } = check {
        let source = space(&note)?;
        let consumer = space(&book)?;
        let deadline = |turn: &super::super::create::Turn| {
            let live = turn.slot.live.as_ref().unwrap();
            let cache = live.notes.foreign.borrow();
            let last = cache.values().next()?.expiry.0?;
            Some((last + 1) as u64 * 1000)
        };
        let left = |until: u64| std::time::Duration::from_millis(until.saturating_sub(now()));

        // A page of the source shows the answer to its request.
        let desc = client.describe_labeled(&note).await?;
        let Some(Entity::Row(id)) = note.entity() else {
            panic!()
        };
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 41,
            space: source.to_vec(),
            instance: id.to_vec(),
            view: desc.exports.iter().find(|e| e.name == "title").unwrap().id,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
        .encode_read(&ReadOptions::default())
        .unwrap();
        let mut asking = socket::open_kind(format!("{endpoint}/ws"), 1, ClientKind::Row)
            .await
            .0;
        exchange(&mut asking, request.clone()).await;
        shared.turn(source).await?.slot.update(|live| {
            live.drive_connectors(
                &shared.policy,
                &mut None,
                std::task::Waker::noop(),
                &mut None,
                &mut None,
            )
        })?;
        drop(asking);
        let mut reader = socket::open_kind(format!("{endpoint}/ws"), 1, ClientKind::Row)
            .await
            .0;
        let shown = titles(exchange(&mut reader, request).await);

        let reply = exchange(&mut socket, subscribe("headings", false, 1)).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        let expires = deadline(&shared.turn(consumer).await?);
        let held = shared.turn(source).await?;
        // The interval can end and evict the provider while the page opens.
        if now() + margin >= end || expires.is_some_and(|expiry| expiry > end) {
            drop(held);
            stop.cancel();
            server.await??;
            return Err(LATE.into());
        }
        assert_eq!((expires, shown), (Some(end), vec!["done".to_owned()]));
        // Shortly before the end, the page still uses the cached answer.
        tokio::time::sleep(left(end - margin)).await;
        let warm = exchange(&mut socket, window.clone()).await;
        let late = now() >= end;
        drop(held);
        if late {
            stop.cancel();
            server.await??;
            return Err(LATE.into());
        }
        assert!(
            matches!(&warm, ServerMessage::Frame(f) if f.deltas.iter().any(|d| d.request_id == Some(42))),
            "{warm:?}"
        );

        // At the end, both pages change with no message from a client. The
        // source issues the request again (EFFECT-27), and its page shows the
        // new answer.
        for (page, text) in [(&mut reader, Some("second")), (&mut socket, None)] {
            loop {
                let wait = left(end) + std::time::Duration::from_secs(30);
                let update = tokio::time::timeout(wait, socket::receive(page))
                    .await
                    .expect("an update with no message from a client");
                assert!(now() >= end);
                let ServerMessage::Frame(frame) = update else {
                    panic!("{update:?}")
                };
                let shows = |text| frame.deltas.iter().any(|d| has_text(&d.delta, true, text));
                if text.is_none_or(shows) {
                    break;
                }
            }
        }
        stop.cancel();
        server.await??;
        return Ok(());
    }
    let held = shared.turn(space(&note)?).await?;
    busy(
        exchange(&mut socket, subscribe("available", true, 2)).await,
        2,
        41,
    );
    busy(
        exchange(&mut socket, subscribe("headings", true, 1)).await,
        1,
        41,
    );
    {
        let turn = shared.turn(space(&book)?).await?;
        let live = turn.slot.live.as_ref().unwrap();
        assert!(live.notes.busy_sources.borrow().is_empty());
    }

    // A live view opens with the author's fallback, or with the reason in place
    // of the title. It receives a replacement as soon as the provider is free.
    // Its refresh can hold this space until then, so only one view opens here.
    let mut views = [("available", 3), ("headings", 1)];
    if matches!(check, Check::Windows) {
        views.reverse();
    }
    let [(name, sub_id), (later, later_id)] = views;
    let baseline = exchange(&mut socket, subscribe(name, false, sub_id)).await;
    drop(held);
    let ServerMessage::First(baseline) = baseline else {
        panic!("{baseline:?}")
    };
    assert_eq!(baseline.sub_id, sub_id);
    let missing = match name {
        "headings" => vec![UnavailableReason::Syncing],
        _ => vec![],
    };
    assert_eq!(reasons(&baseline.rows, false), missing);
    let ServerMessage::Frame(refresh) = socket::receive(&mut socket).await else {
        panic!("Missing provider refresh")
    };
    assert_eq!(refresh.deltas[0].sub_id, sub_id);

    let retry = exchange(&mut socket, subscribe("available", true, 2)).await;
    assert!(matches!(&retry, ServerMessage::First(m) if m.sub_id == 2));
    let title = titles(retry).remove(0);
    assert_ne!(title, "unavailable");
    assert!(has_text(&refresh.deltas[0].delta, true, &title));
    let retry = exchange(&mut socket, subscribe(later, false, later_id)).await;
    assert!(matches!(retry, ServerMessage::First(m) if m.sub_id == later_id));

    let held = shared.turn(space(&note)?).await?;
    if matches!(check, Check::Clock) {
        // The directory uses wall-clock seconds for demand response selection.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    }
    let warm = exchange(&mut socket, window.clone()).await;
    assert!(
        matches!(&warm, ServerMessage::Frame(f) if f.deltas.iter().any(|d| d.request_id == Some(42))),
        "Expected a warm window while the writer was busy, got {warm:?}"
    );
    drop(held);
    if matches!(check, Check::Basis | Check::Transitive | Check::Diamond) {
        let mut sources = providers.iter().map(space).collect::<Result<Vec<_>, _>>()?;
        if matches!(check, Check::Transitive | Check::Diamond) {
            sources.push(space(&replacement)?);
        }
        sources.sort_unstable();
        // The diamond needs a warm first edge. Start the linear cases cold.
        if !diamond {
            for id in std::iter::once(space(&book)?).chain(sources.iter().copied()) {
                let mut turn = shared.turn(id).await.unwrap();
                let live = turn.slot.live.as_mut().unwrap();
                live.notes.foreign.get_mut().clear();
            }
        }
        let mut writers = Vec::new();
        for nonce in [33, 34] {
            // The second commit must reuse every source while its writer is held.
            if nonce == 34 {
                for &source in &sources {
                    writers.push(shared.turn(source).await.unwrap());
                }
            }
            let message = ClientMessage::Event(event(
                space(&book)?,
                *instance,
                view("duplicate"),
                description.plan_hash,
                nonce,
            ));
            if diamond && nonce == 33 {
                let source = space(&replacement)?;
                let Some(Entity::Row(id)) = replacement.entity() else {
                    panic!()
                };
                let leaf = client.describe_labeled(&replacement).await?;
                let rename = leaf.exports.iter().find(|e| e.name == "rename").unwrap();
                let write = event(source, *id, rename.id, leaf.plan_hash, 32);
                let before = shared.heads.get(source).unwrap().root.positions().batch;
                let consumer = space(&book)?;
                let batch = || shared.heads.get(consumer).unwrap().root.positions().batch;
                let initial = batch();
                {
                    let mut turn = shared.turn(consumer).await.unwrap();
                    let live = turn.slot.live.as_mut().unwrap();
                    let cached = live.notes.foreign.get_mut();
                    assert_eq!(cached.len(), 2);
                    // Composition visits handles in key order. Advance the leaf
                    // after the first shelf contributes its cached position.
                    let (_, first) = cached
                        .iter()
                        .min_by_key(|((_, handle, ..), _)| *handle)
                        .unwrap();
                    first
                        .exports
                        .as_ref()
                        .unwrap()
                        .after_read
                        .replace(Some(write));
                }
                let reply = exchange(&mut socket, message.encode()?).await;
                assert!(
                    matches!(&reply, ServerMessage::Frame(f) if matches!(f.outcomes[0].kind, crate::protocol::Outcome::Busy{..})),
                    "{reply:?}"
                );
                assert!(shared.heads.get(source).unwrap().root.positions().batch > before);
                assert_eq!(batch(), initial);
            }
            // A refresh of the page can hold a shelf for a moment.
            let frame = settle(&mut socket, &message).await;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                "{frame:?}"
            );
            let turn = shared.turn(space(&book)?).await.unwrap();
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let record = store
                .read(|s| {
                    let pos = s.image_positions()?;
                    commonfabric_core_store::log::read_batch(s, pos.generation, pos.batch)
                })?
                .unwrap();
            let expected = sources
                .iter()
                .map(|&source| {
                    let head = shared.heads.get(source).unwrap();
                    let pos = head.root.positions();
                    commonfabric_core_store::log::RemoteBasisEntry {
                        space_id: source,
                        generation: pos.generation,
                        position: pos.batch,
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(record.remote_basis, expected);
            drop(turn);
            if diamond && nonce == 33 {
                // The retry duplicates the first shelf alongside the two originals.
                let retry = exchange(&mut socket, subscribe("headings", true, 2)).await;
                assert_eq!(titles(retry), ["After", "After", "After"]);
            }
        }
        drop(writers);
        if let Some(gate) = &gate {
            const LABEL: &str = r#"
import {pattern, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
export const Label=pattern((s:PatternState<{piece:InstanceRef<{title:string}>}>)=>({
    title:s.piece.title
}));
"#;
            let (create, saved) = save_source(&mut client, false, 50, LABEL).await?;
            let consumer = space(&book)?;
            let leaf = space(&replacement)?;
            let duplicate = |nonce| {
                ClientMessage::Event(event(
                    consumer,
                    *instance,
                    view("duplicate"),
                    description.plan_hash,
                    nonce,
                ))
            };
            let batch = || shared.heads.get(consumer).unwrap().root.positions().batch;
            // Makes the page read both shelves, and the shelves the leaf. The
            // page forgets that it read the leaf before.
            let clear = async || -> HostResult<()> {
                for page in providers.iter().chain([&book]) {
                    let mut turn = shared.turn(space(page)?).await.unwrap();
                    let live = turn.slot.live.as_mut().unwrap();
                    live.notes.foreign.get_mut().clear();
                    let demands = live.subscribers.values_mut().flat_map(|s| &mut s.demands);
                    for read in demands.filter_map(|(_, d)| d.application.as_mut()) {
                        read.upstream.clear();
                    }
                }
                Ok(())
            };
            // Reads some shelves for the page, as after a read that found them
            // in use.
            let refresh = async |shelves: &[Address]| -> HostResult<()> {
                let mut turn = shared.turn(consumer).await.unwrap();
                let live = turn.slot.live.as_mut().unwrap();
                for page in shelves {
                    let shelf = space(page)?;
                    let notes = &mut live.notes;
                    notes.remote_dependencies.get_mut().insert(shelf);
                    notes.busy_sources.get_mut().insert(shelf);
                }
                shared.finish_sources(live)
            };
            // Waits until no refresh runs, and returns how many the page had.
            // One that repeats would never let this end. Each space that a
            // view reads has one more task, which follows the gate for it.
            let idle = || shared.followed.lock().unwrap().len();
            let tasks = shared.tasks.len() - idle();
            let quiet = async || {
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
                while shared.tasks.len() > tasks + idle() {
                    assert!(tokio::time::Instant::now() < deadline, "still refreshing");
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                shared.refreshes.lock().unwrap().get(&consumer).copied()
            };
            // Waits for the refresh that follows a change of the gate, and
            // expects no other one.
            let refreshed = async |before: Option<usize>| {
                let next = Some(before.unwrap_or(0) + 1);
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
                while quiet().await < next {
                    assert!(tokio::time::Instant::now() < deadline, "no refresh");
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                assert_eq!(quiet().await, next);
            };

            // Checks that the page has read both shelves.
            let shown = async || {
                let mut turn = shared.turn(consumer).await.unwrap();
                let live = turn.slot.live.as_mut().unwrap();
                assert_eq!(live.notes.foreign.get_mut().len(), 2);
            };

            // A request that finds the leaf in use does not refresh the page.
            // Such a refresh would now wait for the leaf. The turn of the last
            // request has ended once the next one starts.
            let before = batch();
            clear().await?;
            let held = shared.turn(leaf).await.unwrap();
            let frame = answer(&mut socket, &duplicate(35)).await;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Busy { .. }),
                "{frame:?}"
            );
            for (message, sub_id, request_id) in [
                (subscribe("available", true, 2), 2, 41),
                (window.clone(), 1, 42),
            ] {
                let limit = std::time::Duration::from_secs(20);
                let reply = tokio::time::timeout(limit, async {
                    let mut reply = exchange(&mut socket, message).await;
                    // A frame of an earlier refresh can still be on its way.
                    while matches!(reply, ServerMessage::Frame(_)) {
                        reply = socket::receive(&mut socket).await;
                    }
                    reply
                });
                busy(reply.await.expect("no refusal"), sub_id, request_id);
            }
            drop(shared.turn(consumer).await.unwrap());
            quiet().await;
            drop(held);

            // An event waits while the host serves the leaf behind the shelves,
            // even with the gate sealed.
            gate.table.seal(&did(&leaf));
            let frame = answer(&mut socket, &duplicate(35)).await;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Busy { .. }),
                "{frame:?}"
            );

            // The page waits for the gate, but no refresh of it does.
            refresh(&providers).await?;
            let waiting = quiet().await;
            assert!(
                shared.watchers.lock().unwrap()[&leaf]
                    .keys()
                    .any(|&(reader, _)| reader == consumer)
            );

            // The page reads the shelves again once the gate admits the leaf.
            gate.table.open(&did(&leaf), 2);
            refreshed(waiting).await;
            shown().await;

            // It waits in the same way for a shelf that it has not shown yet,
            // also after another request of the page.
            let shelf = space(&providers[0])?;
            clear().await?;
            gate.table.seal(&did(&shelf));
            let leases = {
                let mut turn = shared.turn(consumer).await.unwrap();
                let live = turn.slot.live.as_mut().unwrap();
                let leases = live.application.leases.clone();
                live.application
                    .leases
                    .retain(|_, lease| lease.space != shelf);
                leases
            };
            refresh(&providers[..1]).await?;
            refresh(&[]).await?;
            let waiting = quiet().await;
            gate.table.open(&did(&shelf), 2);
            refreshed(waiting).await;
            shown().await;
            {
                let mut turn = shared.turn(consumer).await.unwrap();
                turn.slot.live.as_mut().unwrap().application.leases = leases;
            }

            // A change of the gate also reaches the page if the gate refuses
            // the page's own space at that time.
            gate.table.seal(&did(&leaf));
            clear().await?;
            refresh(&providers).await?;
            quiet().await;
            gate.table.seal(&did(&consumer));
            gate.table.open(&did(&leaf), 3);
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
            let awaits = || {
                let waiting = shared.awaiting_gate.lock().unwrap();
                waiting.iter().any(|&(reader, _)| reader == consumer)
            };
            while !awaits() {
                assert!(tokio::time::Instant::now() < deadline, "the page forgot");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            gate.table.open(&did(&consumer), 2);
            quiet().await;
            shown().await;

            // An event is refused after the leaf has left. A later one waits
            // until the first has its answer.
            clear().await?;
            gate.table.seal(&did(&leaf));
            for nonce in [35, 36] {
                let frame = answer(&mut socket, &duplicate(nonce)).await;
                assert!(
                    matches!(frame.outcomes[0].kind, Outcome::Busy { .. }),
                    "{frame:?}"
                );
                gate.table.forget(&did(&leaf));
            }
            for nonce in [35, 36] {
                let frame = settle(&mut socket, &duplicate(nonce)).await;
                assert!(
                    matches!(&frame.outcomes[0].kind, Outcome::Refused { reason }
                        if reason.class() == crate::protocol::ReasonClass::Unavailable),
                    "{frame:?}"
                );
                // Nothing records a rejected event.
                assert!(matches!(frame.replies[0].kind, Outcome::Rejected { .. }));
            }
            assert_eq!(batch(), before);
            refresh(&providers).await?;
            quiet().await;

            // Making an instance that is bound to the leaf follows the same rule.
            let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
            let input = lock.exports.active["input:entry#Label.piece"].to_string();
            let args = json!({
                "lineage":saved["lineage"], "bindings":{(input):replacement.to_string()}, "root":false
            });
            let refused = client
                .call(&create, args, [52; 32], &mut |_| Ok(false))
                .await?;
            assert_eq!(refused["class"], "unavailable", "{refused}");
        }
        stop.cancel();
        server.await??;
        return Ok(());
    }
    let retry = loop {
        match exchange(&mut socket, window.clone()).await {
            ServerMessage::Frame(frame)
                if frame.deltas.iter().any(|d| d.request_id == Some(42)) =>
            {
                break frame;
            }
            ServerMessage::Frame(_) => continue,
            ServerMessage::Refusal(m) if matches!(m.reason, Refusal::Busy { .. }) => {
                tokio::task::yield_now().await;
            }
            other => panic!("Window retry failed: {other:?}"),
        }
    };
    assert_eq!(retry.deltas[0].request_id, Some(42));
    let consumer = space(&book)?;
    let source = space(&note)?;
    let watched = |source| {
        shared
            .watchers
            .lock()
            .unwrap()
            .get(&source)
            .is_some_and(|targets| targets.keys().any(|(target, _)| *target == consumer))
    };
    assert!(watched(source));
    let mut other = SubscribeMessage {
        sub_id: 4,
        request_id: 43,
        space: consumer.to_vec(),
        instance: shared
            .turn(consumer)
            .await
            .unwrap()
            .slot
            .live
            .as_ref()
            .unwrap()
            .instance
            .to_vec(),
        view: 1,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    };
    assert!(matches!(
        exchange(
            &mut socket,
            ClientMessage::Subscribe(other.clone()).encode()?
        )
        .await,
        ServerMessage::First(_)
    ));
    let retarget = parse_lenient(&format!("{book}/retarget"), None)?;
    let reply = client
        .call(
            &retarget,
            json!({"piece":replacement.to_string()}),
            [31; 32],
            &mut |_| Ok(false),
        )
        .await?;
    assert_eq!(reply["status"], "committed", "{reply}");
    let barrier = shared.turn(consumer).await.unwrap();
    assert!(!watched(source));
    let source = space(&replacement)?;
    assert!(watched(source));
    drop(barrier);
    for sub_id in [1, 3] {
        socket
            .send(Message::Binary(
                ClientMessage::Unsubscribe(crate::protocol::UnsubscribeMessage { sub_id })
                    .encode()?
                    .into(),
            ))
            .await?;
        other.request_id += 1;
        let barrier = ClientMessage::Window(WindowMessage {
            sub_id: 4,
            request_id: other.request_id,
            window: other.window.clone(),
        });
        socket
            .send(Message::Binary(barrier.encode()?.into()))
            .await?;
        loop {
            let ServerMessage::Frame(frame) = socket::receive(&mut socket).await else {
                panic!("missing barrier")
            };
            if frame
                .deltas
                .iter()
                .any(|d| d.sub_id == 4 && d.request_id == Some(other.request_id))
            {
                break;
            }
        }
        let _turn = shared.turn(consumer).await.unwrap();
        assert_eq!(watched(source), sub_id == 1);
    }
    stop.cancel();
    server.await??;
    Ok(())
}

#[cfg(test)]
#[test]
fn declaration_name_handles_imported_modules_collections_and_requests() -> HostResult<()> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let compile = |entry: &str, modules: &[(&str, &str)]| -> (ExecutablePlan, PlanLock) {
        let request = CompileRequest {
            entry: entry.into(),
            modules: modules
                .iter()
                .map(|(path, source)| ((*path).into(), (*source).into()))
                .collect(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let compiled = match compile_in_process(&request) {
            CompileResponse::Analyzed {
                executable: Some(compiled),
                ..
            } => compiled,
            other => panic!("failed to compile declaration_name test pattern: {other:?}"),
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
        let lock = compiled.updated_lock;
        (plan, lock)
    };
    // 1. Imported module path containing `/` with collection-only `[UI]` pattern.
    let imported = r#"
import {pattern, UI, type Default, type PatternState, type PerUser} from "@commonfabric/pattern-language";
interface State { sources: PerUser<Default<{ label: string }[], []>> }
export const Consumer = pattern((s: PatternState<State>) => ({
    [UI]: <div>{s.sources.length}</div>,
}));
"#;
    let entry_reexport = r#"import { Consumer } from "./dir/file.tsx"; export default Consumer;"#;
    let (plan, lock) = compile(
        "main.tsx",
        &[("main.tsx", entry_reexport), ("dir/file.tsx", imported)],
    );
    let expected = lock
        .views
        .active
        .keys()
        .find(|k| k.ends_with(".[UI]"))
        .and_then(|k| k.strip_suffix(".[UI]"))
        .unwrap()
        .to_owned();
    assert!(expected.contains("dir/file.tsx#Consumer"), "{expected}");
    assert_eq!(declaration_name(&plan, &lock), Some(expected.as_str()));
    // 2. Strip views and exports so only collection relations remain (including nested `.a.b` and `/request/0`).
    let mut relation_only = lock.clone();
    relation_only.views.active.clear();
    relation_only.exports.active.clear();
    assert_eq!(
        declaration_name(&plan, &relation_only),
        Some(expected.as_str())
    );
    let rel_id = *plan.relations.keys().next().unwrap();
    for (lock_key, want) in [
        ("dir/file.tsx#Consumer.sources", "dir/file.tsx#Consumer"),
        ("dir/file.tsx#Consumer.a.b", "dir/file.tsx#Consumer"),
        ("entry#Consumer/request/0", "entry#Consumer"),
        ("entry#Consumer/PerUser", "entry#Consumer"),
    ] {
        let mut synthetic = relation_only.clone();
        synthetic.relations.active.clear();
        synthetic.relations.active.insert(lock_key.into(), rel_id.0);
        assert_eq!(
            declaration_name(&plan, &synthetic),
            Some(want),
            "lock_key={lock_key}"
        );
    }
    // 3. Output-only pattern without relations, including dotted export names.
    let provider = r#"
import {pattern, type PatternState} from "@commonfabric/pattern-language";
interface Empty {}
export const Provider = pattern((_s: PatternState<Empty>) => ({
    "stats.count": "ready",
}));
"#;
    let (provider_plan, provider_lock) = compile("main.tsx", &[("main.tsx", provider)]);
    assert!(
        provider_lock
            .views
            .active
            .keys()
            .any(|k| k == "entry#Provider.stats.count"),
        "{:?}",
        provider_lock.views.active
    );
    assert_eq!(
        declaration_name(&provider_plan, &provider_lock),
        Some("entry#Provider")
    );
    // 4. Child with forwarded writable field shares parent's relation in the lock
    //    (where `entry#App/PerSpace` sorts before `entry#Button`), yet resolves to `entry#Button`.
    let writable_child = r#"
import {UI, pattern, handler, type PatternState} from "@commonfabric/pattern-language";
interface Counter { count: number }
const increment = handler<void, Counter>((_, s) => { s.count = s.count + 1; });
export const Button = pattern((s: PatternState<Counter>) => ({
    [UI]: <button onClick={increment(s)}>{s.count}</button>
}));
export const App = pattern((s: PatternState<Counter>) => ({
    [UI]: <Button count={s.count} />
}));
"#;
    let writable_req = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), writable_child.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&writable_req)
    else {
        panic!("failed to compile writable child fixture");
    };
    let app_plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
    let child_plan =
        commonfabric_core_ir::plan::decode_executable(&compiled.links[0].plan_bytes).unwrap();
    assert_eq!(
        declaration_name(&app_plan, &compiled.updated_lock),
        Some("entry#App")
    );
    assert_eq!(
        declaration_name(&child_plan, &compiled.updated_lock),
        Some("entry#Button")
    );
    // 5. A pattern that has only the view it draws, chosen by a handler.
    let chosen = r#"
import {UI, pattern, handler, type Default, type JSX, type PatternRef, type PatternState} from "@commonfabric/pattern-language";
type Fixed = PatternRef<{}, {[UI]: JSX.Element}>;
interface State { kinds: Default<{ kind: Fixed }[], []> }
const Rule = pattern((_: PatternState<{}>) => ({ [UI]: <i>a rule</i> }));
const Help = pattern((_: PatternState<{}>) => ({ [UI]: <b>some help</b> }));
const add = handler<void, State>((_, s) => {
    s.kinds.push({ kind: Rule.bind({}) });
    s.kinds.push({ kind: Help.bind({}) });
});
export const App = pattern((s: PatternState<State>) => ({
    add: add(s),
    [UI]: <p>{s.kinds.map((k) => <k.kind />)}</p>,
}));
"#;
    let response = compile_in_process(&CompileRequest {
        modules: [("main.tsx".into(), chosen.into())].into(),
        ..writable_req
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("failed to compile chosen patterns: {response:?}");
    };
    let mut names: Vec<_> = compiled
        .links
        .iter()
        .map(|link| commonfabric_core_ir::plan::decode_executable(&link.plan_bytes).unwrap())
        .map(|plan| declaration_name(&plan, &compiled.updated_lock).map(str::to_owned))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["entry#Help", "entry#Rule"].map(|name| Some(name.to_owned()))
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_read_that_waits_long_for_a_space_holds_no_other() {
    let root = tempfile::tempdir().unwrap();
    let (directory, spaces) = two_spaces(root.path());
    let shared = &directory.shared;
    let spaces = std::collections::BTreeSet::from(spaces);
    let (&first, &last) = (spaces.first().unwrap(), spaces.last().unwrap());
    let second = std::time::Duration::from_secs(1);
    let held = shared.turn(last).await.unwrap();
    let mut read = std::pin::pin!(shared.ordered_turns(&spaces));
    assert!(tokio::time::timeout(second, &mut read).await.is_err());
    assert!(shared.available(first).is_ok());

    // The read keeps its place before a later writer.
    let mut writer = std::pin::pin!(shared.turn(last));
    assert!(tokio::time::timeout(second, &mut writer).await.is_err());
    drop(held);
    let turns = read.await.unwrap();
    assert!(turns.keys().eq(&spaces));
    assert!(tokio::time::timeout(second, &mut writer).await.is_err());
    drop(turns);
    assert!(writer.await.is_ok());
}
