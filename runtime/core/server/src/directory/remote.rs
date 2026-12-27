//! Instances whose space another server hosts.
//!
//! A space turn reads such an instance from an image that a [`RemoteView`]
//! already holds. The turn never waits for one. It names the images it lacks,
//! and the directory evaluates again when they arrive.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak},
};

use commonfabric_core_abi::peer::ForwardedSession;
use commonfabric_core_exec::{
    Datum, VerifiedPlan, World,
    cfc::Session,
    client::views::Field,
    eval::member,
    runtime::{MemberSnapshot, SpaceMember},
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldType, InterfaceId, UnavailableReason},
};
use commonfabric_core_kernel::{Label, LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    events::PrincipalId, instances::ExternalInstance, log::RemoteBasisEntry, schema::Role,
};
use commonfabric_core_verify::{InstalledPlan, MemberResult};
use tokio_util::sync::DropGuard;

use super::{Shared, SpaceId, routing::Peer, wave::MAX_DERIVATION_HOPS};
use crate::{
    auth::did,
    exec_core::composition::{Exported, Frame, ReferenceSite, SpaceAccess, Unreadable},
    interconnect::{GateRefusal, SpaceLocation},
};

/// The position of a remote space that one image shows. A later cut orders
/// after an earlier one.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Cut {
    /// The epoch at which the host served the space.
    pub epoch: u64,
    pub generation: u64,
    /// The last batch the image includes, as a receipt's remote basis counts.
    pub position: u64,
}

/// Names one viewer's image of one instance through one interface.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ImageKey {
    /// The space that holds the instance.
    pub space: SpaceId,
    pub instance: Id,
    /// The access principal of the viewer's session.
    pub viewer: PrincipalId,
    /// Digest of the delegations, limits and grants the viewer reads under.
    /// Two sessions of a principal share an image only if these agree.
    pub authority: [u8; 32],
    /// The exports that the reading interface requires, by the names the
    /// reader knows them under.
    pub exports: Arc<BTreeSet<String>>,
    /// The spaces the derivation crossed on its way to `space`, from its first
    /// consumer to the space that reads (XSPACE-59).
    pub path: Arc<[SpaceId]>,
    /// How many levels the derivation has open above the instance. Its source
    /// can open what is left of them. This field stays the last one, so that the
    /// keys that differ only in it are next to each other.
    pub open_levels: u8,
}

impl ImageKey {
    /// Names `peer`'s image of `target` through one interface of `reader`,
    /// at the end of `path` and below `open_levels` others.
    pub(super) fn new(
        peer: &Peer,
        target: ExternalInstance,
        reader: &VerifiedPlan,
        interface: InterfaceId,
        path: Vec<SpaceId>,
        open_levels: usize,
    ) -> Option<Self> {
        let required = &reader.interface.requires.get(&interface)?.outputs;
        let exports = required
            .values()
            .map(|output| String::from_utf16(&output.name.current.to_utf16()))
            .collect::<Result<_, _>>()
            .ok()?;
        Some(Self {
            space: target.space,
            instance: target.instance,
            viewer: peer.session.principal,
            authority: peer.verified.read_authority().ok()?,
            exports: Arc::new(exports),
            path: path.into(),
            open_levels: open_levels.try_into().ok()?,
        })
    }

    fn read_by(&self) -> Viewer {
        (self.viewer, self.authority)
    }

    /// The same image for a reader below `open_levels` others.
    pub fn below(&self, open_levels: u8) -> Self {
        Self {
            open_levels,
            ..self.clone()
        }
    }
}

/// What one viewer can read of an instance at one cut of its space.
#[derive(Clone)]
pub struct ExportImage {
    pub cut: Cut,
    /// The verified plan that declares the exports.
    pub plan: Arc<InstalledPlan>,
    /// The viewer's role in the space. A consumer grants at most
    /// [`Role::Reader`] through an image.
    pub role: Role,
    /// The label of everyone who can read the space, joined with that of the
    /// inputs through which the instance passes on the exports.
    pub audience: Label,
    /// The label on the instance's existence.
    pub existence: Label,
    /// Readable exports by their current name.
    pub fields: Arc<BTreeMap<String, Field>>,
    /// Exports whose value the provider still awaits.
    pub pending: BTreeSet<String>,
    /// The space's members, if the reading plan lists them.
    pub members: Option<Vec<SpaceMember>>,
    /// The cuts of other spaces that the exports were computed from.
    pub sources: Vec<RemoteBasisEntry>,
    /// The most levels that the provider had open below the instance.
    pub levels: usize,
}

impl ExportImage {
    /// Whether an image that was asked for below `asked` levels also answers a reader
    /// below `open` levels (XSPACE-59). The reader needs room for all levels of the
    /// image. An image that used every level it had can lack an instance, which a
    /// reader with more room would see.
    pub fn answers(&self, asked: u8, open: u8) -> bool {
        let left = |above: u8| MAX_DERIVATION_HOPS.saturating_sub(above.into());
        asked == open || self.levels < left(asked) && self.levels <= left(open)
    }

    pub(super) fn basis(&self, space: SpaceId) -> RemoteBasisEntry {
        RemoteBasisEntry {
            space_id: space,
            generation: self.cut.generation,
            position: self.cut.position,
        }
    }

    /// Returns one export as the reader's contract declares it. An image holds
    /// no rows, so it cannot supply an array that the provider lists as rows.
    fn export(
        &self,
        plan: &VerifiedPlan,
        name: &str,
        ty: &FieldType,
        shape: Option<&MemberResult>,
        labels: &mut LabelDictionary,
    ) -> Option<Datum> {
        let field = self.fields.get(name)?;
        let Some(shape) = shape else {
            return field.restore(plan, ty, labels).ok();
        };
        let column = shape.column?;
        let mut columns = plan.interface.outputs.get(&shape.view)?.fields.values();
        let column = columns.find(|field| field.field == column)?;
        let value = field.restore(plan, &column.ty, labels).ok()?;
        member::column(shape, &value, labels, &mut 16_777_216).ok()
    }

    /// Whether the viewer may learn that the instance exists. A reference
    /// must never reveal a protected existence label.
    pub(super) fn visible(&self) -> bool {
        self.role.can_read()
            && self.existence == Label::default()
            && !self.audience.confidentiality.iter().any(Vec::is_empty)
    }

    /// Projects the exports into the reader's world, under the checks that
    /// a local provider's exports pass.
    pub(super) fn project(
        &self,
        peer: &Peer,
        reader: &VerifiedPlan,
        world: &mut World,
        session: &Session,
        (handle, interface, known): (Id, InterfaceId, &mut TimedLabel),
        labels: &mut LabelDictionary,
    ) -> Option<crate::HostResult<()>> {
        if !peer.active() || peer.verified.live(crate::lifecycle::now()).is_err() {
            return None;
        }
        let viewer = did(&peer.session.principal.0);
        if !self.role.can_read() {
            world.project_sender(handle, &viewer, labels).ok()?;
            return None;
        }
        if !self.visible() || !peer.shares(&self.audience, session.clearance()) {
            return None;
        }
        let audience = labels.intern(self.audience.clone()).ok()?;
        *known = audience.clone();
        let plan = self.plan.verified();
        let projected = Frame::project_exports(
            reader,
            ReferenceSite {
                selected: None,
                handle,
                interface,
                audience: audience.clone(),
                path: Label::default(),
                access: SpaceAccess::new(Some(Role::Reader), false)?,
            },
            &plan,
            &viewer,
            false,
            labels,
            world,
            session,
            |name, ty, shape, labels| {
                if self.pending.contains(name) {
                    return Ok(Err(Unreadable::Syncing(labels.public())));
                }
                let value = self.export(&plan, name, ty, shape, labels);
                let export = value.map(|value| Exported {
                    value,
                    plain: false,
                });
                Ok(export.ok_or(Unreadable::Refused(labels.public())))
            },
        );
        if let Err(error) = projected {
            // Only a provider that does not fit has a reason of its own. A plan
            // that delegates stands for an owner that the viewer may not see.
            let unfit = error.is::<crate::exec_core::composition::Unfit>();
            return (unfit && plan.interface.delegate.is_none()).then_some(Err(error));
        }
        if reader.reads_space_members() {
            let members = MemberSnapshot::new(self.members.as_deref()?, audience);
            world
                .instance_members
                .insert(handle, (viewer.as_str().into(), members));
        }
        Some(Ok(()))
    }
}

/// What a [`RemoteView`] knows about an image.
#[derive(Clone)]
pub enum RemoteLookup {
    Ready(Arc<ExportImage>),
    /// No image is held and a fetch could supply one.
    Pending,
    /// The space's host refused the viewer, or no server is known to hold the
    /// space. It gives no reason, so an absent instance, a forbidden one and a
    /// space that never existed look alike.
    Refused,
    /// A server is known to hold the space, and it cannot be reached.
    Unavailable,
}

impl RemoteLookup {
    /// Whether an evaluation that saw `self` would see nothing new in `other`.
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Ready(a), Self::Ready(b)) => Arc::ptr_eq(a, b),
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

/// Holds images of remote instances. A space turn calls these methods, so an
/// implementation must answer from memory. It must not block, wait for the
/// network, or call back into the directory from [`get`](Self::get) or
/// [`need`](Self::need).
///
/// Time alone can change an image, for example at the end of the day. The
/// directory does not know when, so the implementation reports the new image
/// through [`Arrivals::changed`], even if its cut is the same.
pub trait RemoteView: Send + Sync + 'static {
    /// Returns what is held for `key` now.
    fn get(&self, key: &ImageKey) -> RemoteLookup;

    /// Queues a fetch of an image newer than the one [`get`](Self::get)
    /// returns. The queue is bounded and holds each key at most once.
    fn need(&self, key: ImageKey);

    /// Receives the handle that reports changed answers. The directory calls
    /// this once, before its first lookup.
    fn attach(&self, _arrivals: Arrivals) {}

    /// Lends the evidence behind the images of one viewer under one
    /// [`ImageKey::authority`]. The session that brought it owns it, so a view
    /// keeps a [`Weak`] and stops using it when the session ends.
    fn admit(&self, _viewer: PrincipalId, _authority: [u8; 32], _evidence: &Arc<ForwardedSession>) {
    }

    /// Whether any remote space can be read. A directory whose view returns
    /// `false` reads only the spaces it hosts.
    fn connected(&self) -> bool {
        true
    }
}

/// Reaches no other server.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRemoteView;

impl RemoteView for NoRemoteView {
    fn get(&self, _key: &ImageKey) -> RemoteLookup {
        RemoteLookup::Unavailable
    }

    fn need(&self, _key: ImageKey) {}

    fn connected(&self) -> bool {
        false
    }
}

/// Lets a [`RemoteView`] tell its directory about new answers, and learn
/// which answers the directory still uses.
#[derive(Clone)]
pub struct Arrivals(Weak<Shared>);

impl Arrivals {
    pub(super) fn new(directory: Weak<Shared>) -> Self {
        Self(directory)
    }

    /// Wakes the events that wait for an image and refreshes the views that
    /// read `space`. Call this once [`RemoteView::get`] returns the new
    /// answer. It does not block.
    pub fn changed(&self, space: SpaceId) {
        if let Some(directory) = self.0.upgrade() {
            directory.remote_changed(space);
        }
    }

    /// Whether a live view of this viewer reads `space` through its images.
    /// A view counts only once the turn that first evaluated it has ended.
    pub fn watched(&self, space: SpaceId, viewer: PrincipalId, authority: [u8; 32]) -> bool {
        // A view reads a space that this server holds in place.
        let Some(directory) = self.0.upgrade().filter(|shared| shared.elsewhere(space)) else {
            return false;
        };
        // The last reference to a peer must not drop under the lock.
        let peers: Vec<_> = directory
            .watchers
            .lock()
            .unwrap()
            .get(&space)
            .into_iter()
            .flat_map(|watchers| watchers.values().filter_map(Weak::upgrade))
            .collect();
        peers.iter().any(|peer| {
            peer.session.principal == viewer
                && peer.active()
                && peer.verified.read_authority().ok() == Some(authority)
        })
    }
}

/// The immutable source of one space's rows in an evaluation.
#[derive(Clone)]
pub(super) enum SourceCut {
    /// A head of a space on this server, and its position in the shared rows,
    /// which is still known after the writer has retired the head.
    Local(Weak<crate::exec_core::PublishedSpaceHead>, u64),
    Remote(Weak<ExportImage>),
}

impl SourceCut {
    pub fn local(head: &Arc<crate::exec_core::PublishedSpaceHead>) -> Self {
        Self::Local(Arc::downgrade(head), head.root.positions().space_position)
    }

    /// The position in the shared rows of a space on this server.
    pub fn space_position(&self) -> Option<u64> {
        match self {
            Self::Local(_, position) => Some(*position),
            Self::Remote(_) => None,
        }
    }

    /// Whether both name one cut, given that their positions agree. A local
    /// writer can publish two heads at one position. An image names its cut
    /// by the position alone.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a, _), Self::Local(b, _)) => a.ptr_eq(b),
            _ => true,
        }
    }

    pub fn is_head(&self, head: &Arc<crate::exec_core::PublishedSpaceHead>) -> bool {
        matches!(self, Self::Local(old, _) if old.ptr_eq(&Arc::downgrade(head)))
    }

    pub fn image(&self) -> Option<&Weak<ExportImage>> {
        match self {
            Self::Local(..) => None,
            Self::Remote(image) => Some(image),
        }
    }

    pub fn head(&self) -> Option<Arc<crate::exec_core::PublishedSpaceHead>> {
        match self {
            Self::Local(head, _) => head.upgrade(),
            Self::Remote(_) => None,
        }
    }
}

/// The images an event lacks. A key that has an image at another cut than
/// its siblings carries that cut, because the same image cannot settle it.
pub(super) type Missing = BTreeMap<ImageKey, Option<Cut>>;

/// Whether an evaluation could make progress on `key`.
pub(super) fn settled(view: &dyn RemoteView, key: &ImageKey, stale: Option<Cut>) -> bool {
    match view.get(key) {
        RemoteLookup::Pending => false,
        RemoteLookup::Ready(image) => stale != Some(image.cut),
        RemoteLookup::Refused | RemoteLookup::Unavailable => true,
    }
}

/// The images that one evaluation has consulted. A nested provider borrows
/// its consumer's pass, so that every edge into a space sees one cut.
#[derive(Default)]
pub(super) struct Pass {
    /// Whether the result only reaches viewers. Any other evaluation can
    /// decide a commit. A commit does not check that the remote cut is still
    /// current, so the remote values are withheld from that evaluation.
    pub display: bool,
    /// A peer reads the exports of this space. A closed space here leaves
    /// a gap in the exports that read it. A third server still has to wait.
    pub exporting: bool,
    /// Whether the result is a request to a service. The values of a space that
    /// is in use are withheld from it, so that it does not depend on their
    /// absence.
    pub request: bool,
    /// Whose evaluation this is. One turn can evaluate for several viewers,
    /// whose images arrive separately and can show different cuts.
    viewer: Option<Viewer>,
    reads: BTreeMap<ImageKey, RemoteLookup>,
    cuts: BTreeMap<(Viewer, SpaceId), (ImageKey, Cut)>,
    /// The instances that a later image can still show the viewer.
    awaited: BTreeSet<(Viewer, SpaceId, Id)>,
    /// The spaces that this server holds and could not open. One that never
    /// existed or was deleted opens without an error.
    pub closed: BTreeSet<SpaceId>,
    pub missing: Missing,
    /// The remote spaces that the current provider refers to.
    pub touched: BTreeSet<SpaceId>,
    /// The other spaces that could not be read now, but might be read later.
    pub lacking: BTreeSet<SpaceId>,
}

/// The principal and authority of an [`ImageKey`].
type Viewer = (PrincipalId, [u8; 32]);

impl Pass {
    /// Starts an evaluation for `peer`. Returns whether the turn evaluated
    /// for another viewer until now.
    pub fn begin(&mut self, peer: &Peer, display: bool) -> bool {
        self.display = display;
        let authority = peer.verified.read_authority().ok();
        let viewer = authority.map(|authority| (peer.session.principal, authority));
        std::mem::replace(&mut self.viewer, viewer) != viewer
    }

    /// Returns the image for `key`, or requests the image that is lacking.
    pub fn read(&mut self, view: &dyn RemoteView, key: &ImageKey) -> RemoteLookup {
        use std::collections::btree_map::Entry;
        self.touched.insert(key.space);
        let found = self
            .reads
            .entry(key.clone())
            .or_insert_with(|| view.get(key))
            .clone();
        match &found {
            RemoteLookup::Pending => self.lack(view, key.clone(), None),
            RemoteLookup::Ready(image) => match self.cuts.entry((key.read_by(), key.space)) {
                Entry::Vacant(slot) => {
                    slot.insert((key.clone(), image.cut));
                }
                Entry::Occupied(slot) if slot.get().1 == image.cut => (),
                Entry::Occupied(slot) => {
                    let (first, cut) = slot.get().clone();
                    let (older, cut) = if cut < image.cut {
                        (first, cut)
                    } else {
                        (key.clone(), image.cut)
                    };
                    self.await_image(key);
                    self.lack(view, older, Some(cut));
                    return RemoteLookup::Pending;
                }
            },
            RemoteLookup::Unavailable => {
                self.await_image(key);
            }
            RemoteLookup::Refused => (),
        }
        found
    }

    /// Why a view that could not project `target` has no values of it.
    /// XSPACE-56 has a source that is loading or out of reach read as
    /// `syncing`. Any other cause reads as `refused`, which tells the viewer
    /// nothing more. `busy` holds the local spaces that gave no turn.
    pub fn absence(
        &self,
        directory: &Shared,
        target: &ExternalInstance,
        busy: &BTreeSet<SpaceId>,
    ) -> UnavailableReason {
        let awaited = self.viewer.is_some_and(|viewer| {
            self.awaited
                .contains(&(viewer, target.space, target.instance))
        });
        let closed = self.closed.contains(&target.space);
        if awaited || closed || busy.contains(&target.space) && !directory.unlocated(target.space) {
            UnavailableReason::Syncing
        } else {
            UnavailableReason::Refused
        }
    }

    fn await_image(&mut self, key: &ImageKey) {
        self.lacking.insert(key.space);
        self.awaited
            .insert((key.read_by(), key.space, key.instance));
    }

    // An event names every image it lacks before the directory requests
    // them, outside the turn. A view has no later point to do so.
    fn lack(&mut self, view: &dyn RemoteView, key: ImageKey, stale: Option<Cut>) {
        self.await_image(&key);
        if self.display {
            view.need(key);
        } else {
            self.missing.insert(key, stale);
        }
    }

    /// Whether this evaluation asked for an image of `space`.
    pub fn consulted(&self, space: SpaceId) -> bool {
        self.reads.keys().any(|key| key.space == space)
    }

    /// Whether the view now answers differently for an image of `space`.
    pub fn changed(&self, view: &dyn RemoteView, space: SpaceId) -> bool {
        self.reads
            .iter()
            .any(|(key, seen)| key.space == space && !view.get(key).same(seen))
    }

    /// Requests a newer image in place of one whose sources disagree with
    /// another cut in this evaluation.
    pub fn outdated(&mut self, view: &dyn RemoteView, image: &Weak<ExportImage>) {
        let key = self.reads.iter().find_map(|(key, seen)| {
            matches!(seen, RemoteLookup::Ready(held) if image.ptr_eq(&Arc::downgrade(held)))
                .then(|| key.clone())
        });
        if let Some(key) = key {
            let stale = image.upgrade().map(|image| image.cut);
            self.lack(view, key, stale);
        }
    }

    /// Whether one of the viewer's images was computed from another cut of a
    /// space this evaluation read at `basis`. Requests a newer image if so.
    pub fn contradicts(&mut self, view: &dyn RemoteView, basis: &RemoteBasisEntry) -> bool {
        let stale: Vec<_> = self
            .reads
            .iter()
            .filter(|(key, _)| Some(key.read_by()) == self.viewer)
            .filter_map(|(key, seen)| match seen {
                RemoteLookup::Ready(image) => Some((key.space, image)),
                _ => None,
            })
            .filter(|(space, image)| {
                let own = image.basis(*space);
                let mut cuts = image.sources.iter().chain([&own]);
                cuts.any(|cut| cut.space_id == basis.space_id && cut != basis)
            })
            .map(|(_, image)| Arc::downgrade(image))
            .collect();
        stale.iter().for_each(|image| self.outdated(view, image));
        !stale.is_empty()
    }

    /// Whether `image` and another image in this evaluation show different
    /// cuts of one space. Requests newer images of both if so.
    pub fn mixes(
        &mut self,
        view: &dyn RemoteView,
        space: SpaceId,
        image: &Arc<ExportImage>,
    ) -> bool {
        let own = image.basis(space);
        let mut mixed = false;
        for basis in image.sources.iter().chain([&own]) {
            mixed |= self.contradicts(view, basis);
        }
        if mixed {
            self.outdated(view, &Arc::downgrade(image));
        }
        mixed
    }

    /// The canonical address of an instance this evaluation has shown to
    /// the peer.
    pub fn address(&self, peer: &Peer, target: &ExternalInstance) -> Option<String> {
        use commonfabric_core_address::{Address, Entity};
        let authority = peer.verified.read_authority().ok()?;
        self.reads
            .iter()
            .any(|(key, seen)| {
                (key.viewer, key.authority) == (peer.session.principal, authority)
                    && (key.space, key.instance) == (target.space, target.instance)
                    && matches!(seen, RemoteLookup::Ready(image) if image.visible())
            })
            .then(|| {
                Address::new(
                    peer.authority.clone(),
                    Some(did(&target.space)),
                    Some(Entity::Row(*target.instance.as_bytes())),
                    vec![],
                )
                .ok()
                .map(|address| address.to_string())
            })
            .flatten()
    }

    /// Adds what a separate evaluation of the same turn consulted.
    pub fn absorb(&mut self, other: Self) {
        self.reads.extend(other.reads);
        self.cuts.extend(other.cuts);
        self.awaited.extend(other.awaited);
        self.closed.extend(other.closed);
        self.missing.extend(other.missing);
        self.touched.extend(other.touched);
        self.lacking.extend(other.lacking);
    }
}

impl Shared {
    /// Whether nothing shows that `id` exists. A space that never existed
    /// reads as one that refuses the viewer (XSPACE-56).
    fn unlocated(&self, id: SpaceId) -> bool {
        self.unserved(id)
            && self.space_location(id) == SpaceLocation::Unknown
            && !self.has_departed(id)
    }

    /// Whether `id` can only be read through the remote view.
    pub(super) fn elsewhere(&self, id: SpaceId) -> bool {
        self.remote.connected() && self.unserved(id)
    }

    /// Whether `id` can become readable here again without the remote view.
    pub(super) fn returns(&self, id: SpaceId) -> bool {
        !self.unserved(id)
            || matches!(
                self.space_location(id),
                SpaceLocation::Here | SpaceLocation::Parked
            )
    }

    /// Whether the gate has no view of `id`. A space this host has sealed is
    /// still its own.
    fn unserved(&self, id: SpaceId) -> bool {
        self.gate.as_ref().is_some_and(|gate| {
            matches!(
                gate.check(&did(&id), 0),
                Err(GateRefusal::GateClosed { current: None })
            )
        })
    }

    /// Refreshes the views that read `space` after each change of the gate's
    /// answer that lets them read it, in place or through the remote view,
    /// until the returned guard drops. A space that moves commits nothing
    /// here, so its views would not learn of the move otherwise.
    pub(super) fn follow_gate(&self, space: SpaceId) -> Option<DropGuard> {
        // Without a runtime no request has run, so there is no view.
        let runtime = self.runtime.get()?;
        let mut changes = self.gate.as_ref()?.changes(&did(&space));
        let ended = self.stop.child_token();
        let guard = ended.clone().drop_guard();
        let directory = self.weak.clone();
        let follow = async move {
            while changes.changed().await.is_ok() {
                let Some(directory) = directory.upgrade() else {
                    return;
                };
                if directory.readable(space).await {
                    directory.refresh_readers(space);
                }
            }
        };
        self.tasks.spawn_on(
            async move {
                ended.run_until_cancelled(follow).await;
            },
            runtime,
        );
        Some(guard)
    }

    /// Whether the views that read `space` can read it now. While they cannot,
    /// they keep what they show.
    async fn readable(self: &Arc<Self>, space: SpaceId) -> bool {
        // The last reference to a peer must not drop under the lock.
        let peers: Vec<_> = {
            let watchers = self.watchers.lock().unwrap();
            let entries = watchers.get(&space).into_iter().flatten();
            entries.filter_map(|(_, peer)| peer.upgrade()).collect()
        };
        if self.elsewhere(space) {
            // A wish reads its viewer's home only in place.
            return peers.iter().any(|peer| !peer.uses_home(space));
        }
        let Ok(mut turn) = self.turn(space).await else {
            return false;
        };
        if !peers.iter().any(|peer| peer.uses_home(space)) {
            return true;
        }
        let directory = self.clone();
        let opened = tokio::task::spawn_blocking(move || {
            directory
                .publish_loaded(&mut turn)
                .map_err(|error| error.to_string())
        });
        match opened.await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                crate::auth::log_error("Cannot reopen a home for its views", error);
                false
            }
            Err(_) => false,
        }
    }

    fn remote_changed(self: &Arc<Self>, space: SpaceId) {
        self.arrivals.send_replace(());
        self.refresh_readers(space);
    }

    fn refresh_readers(self: &Arc<Self>, space: SpaceId) {
        // Without a runtime no request has run, so no view can be stale.
        if let Some(runtime) = self.runtime.get() {
            let directory = self.clone();
            self.tasks
                .spawn_blocking_on(move || directory.invalidate_home(space), runtime);
        }
    }
}

#[cfg(any(test, debug_assertions))]
pub(super) use turn::Active;
#[cfg(any(test, debug_assertions))]
pub use turn::assert_not_in_turn;

/// Marks threads that run inside a space turn.
#[cfg(any(test, debug_assertions))]
mod turn {
    use std::{cell::Cell, marker::PhantomData};

    thread_local! {
        static DEPTH: Cell<usize> = const { Cell::new(0) };
    }

    /// Marks this thread as inside a turn until it drops.
    pub(in crate::directory) struct Active(PhantomData<*const ()>);

    impl Active {
        pub fn enter() -> Self {
            DEPTH.set(DEPTH.get() + 1);
            Self(PhantomData)
        }
    }

    impl Drop for Active {
        fn drop(&mut self) {
            DEPTH.set(DEPTH.get() - 1);
        }
    }

    /// Panics if this thread is changing a space. A peer client calls this
    /// before it blocks, because the turn would hold up the whole space.
    #[track_caller]
    pub fn assert_not_in_turn() {
        assert_eq!(DEPTH.get(), 0, "A peer request ran inside a space turn");
    }
}

#[cfg(test)]
pub(crate) mod tests;
