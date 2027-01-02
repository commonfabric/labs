//! Publishes committed root images to readers of the same principal.

use super::*;
use commonfabric_core_exec::{
    Datum, Refusal, RowKey, VerifiedPlan, World, cfc::Session, wish, wish::Root as _,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::{ExternalInstance, Instance};

use super::composition::SpaceAccess;
use crate::{directory::application::Askers, lifecycle::chain::Verified};
use std::{
    sync::{Mutex, RwLock},
    time::Instant,
};

enum Home {
    Unregistered,
    Ready(Arc<Snapshot>),
    Published(HeadReader),
}

/// When the server tries a closed space again, and when it found the space
/// damaged. A damaged space stays closed until a restart.
type Closed = (Option<Instant>, Option<Instant>);

/// The spaces of this server that cannot be opened now.
#[derive(Clone, Default)]
pub(crate) struct ClosedSpaces(Arc<RwLock<BTreeMap<[u8; 32], Closed>>>);

impl ClosedSpaces {
    /// Notes that a space is closed, and until when, or that it is open.
    pub fn set(&self, id: [u8; 32], closed: Option<Closed>) {
        let mut spaces = self.0.write().expect("closed spaces");
        match closed {
            Some(times) => spaces.insert(id, times),
            None => spaces.remove(&id),
        };
    }

    fn contains(&self, id: [u8; 32]) -> bool {
        self.0.read().expect("closed spaces").contains_key(&id)
    }

    /// How long a client waits before it repeats a request that needs `id`. A
    /// space that has reopened in the meantime needs no wait.
    pub fn retry_ms(&self, id: [u8; 32]) -> u32 {
        let spaces = self.0.read().expect("closed spaces");
        let now = || (Some(Instant::now()), None);
        let (reopen_at, damaged_at) = spaces.get(&id).copied().unwrap_or_else(now);
        crate::directory::retry_ms(reopen_at, damaged_at)
    }
}

enum Offers {
    From(Arc<Snapshot>),
    Nothing,
    Unknown,
}

#[derive(Clone, Default)]
pub(crate) struct Homes {
    snapshots: Arc<RwLock<BTreeMap<[u8; 32], Home>>>,
    pub(crate) heads: Arc<HeadTable>,
    pub(crate) closed: ClosedSpaces,
    /// The wishes for another type than the one on offer, and those with a field
    /// whose required integrity nothing checks. The log names each once, because
    /// a page finds the same one at every refresh.
    pub(crate) misfits: Arc<Mutex<BTreeSet<wish::Misfit>>>,
    /// Set for a read on a copy of its space, which has no homes.
    copied: Option<commonfabric_core_store::binding::Copied>,
}

/// How many misfits the server remembers. Past it, the log can repeat one.
const MISFITS: usize = 1024;

impl Homes {
    /// For a read on a copy of a space. It offers no home, and the copy notes
    /// when a plan looks for one.
    pub(crate) fn reading_copy(&self, copied: commonfabric_core_store::binding::Copied) -> Self {
        Self {
            misfits: self.misfits.clone(),
            copied: Some(copied),
            ..Default::default()
        }
    }

    fn report_misfits(&self, world: &mut World) {
        let known = self.misfits.clone();
        world.wishes.misfit = Some(std::rc::Rc::new(move |found| {
            let mut known = known.lock().expect("reported misfits");
            if known.len() >= MISFITS {
                known.clear();
            }
            if known.insert(found) {
                diagnostics::misfit(found.plan, found.input, found.unchecked);
            }
        }));
    }

    pub(super) fn park(&self, id: [u8; 32], snapshot: Arc<Snapshot>) {
        self.snapshots
            .write()
            .expect("home snapshots")
            .insert(id, Home::Ready(snapshot));
    }

    pub(super) fn mount(&self, id: [u8; 32], reader: HeadReader) {
        self.snapshots
            .write()
            .expect("home snapshots")
            .insert(id, Home::Published(reader));
    }

    pub fn get(&self, id: [u8; 32]) -> Option<Arc<Snapshot>> {
        match self.find(id) {
            Offers::From(home) => Some(home),
            Offers::Nothing | Offers::Unknown => None,
        }
    }

    /// What the home of the principal `id` offers. A space at that address that
    /// they do not own is not their home, so they have none (LANG-114).
    fn find(&self, id: [u8; 32]) -> Offers {
        let published = |head: &engine::PublishedSpaceHead| {
            if head.space != id || head.roles.role(PrincipalId(id)) != Some(Role::Owner) {
                return Offers::Nothing;
            }
            head.home().cloned().map_or(Offers::Nothing, Offers::From)
        };
        if let Some(head) = self.heads.get(id) {
            return published(&head);
        }
        match self.snapshots.read().expect("home snapshots").get(&id) {
            Some(Home::Published(reader)) => reader
                .load()
                .map_or(Offers::Unknown, |head| published(&head)),
            Some(Home::Ready(snapshot)) => Offers::From(snapshot.clone()),
            // A caller asks after `load_home`, which fails for a home that
            // exists and cannot be read now, and after `waits`, which names one
            // that cannot be opened.
            Some(Home::Unregistered) | None => Offers::Nothing,
        }
    }

    /// Whether the Home `id` cannot be read now, so nobody knows what it
    /// offers.
    pub(crate) fn waits(&self, id: [u8; 32]) -> bool {
        self.closed.contains(id) && self.get(id).is_none()
    }

    pub(crate) fn unregistered(&self, id: [u8; 32]) {
        self.snapshots
            .write()
            .expect("home snapshots")
            .insert(id, Home::Unregistered);
    }

    /// Retains only roots with a resident writer or an active consumer.
    pub(crate) fn retain(&self, keep: impl Fn(&[u8; 32]) -> bool) {
        self.snapshots
            .write()
            .expect("home snapshots")
            .retain(|id, _| keep(id));
    }

    pub fn remove(&self, id: [u8; 32]) {
        self.snapshots.write().expect("home snapshots").remove(&id);
    }

    /// Resolves an external instance handle carried through a Home wish (DATA-95).
    pub(crate) fn external(
        &self,
        actor: PrincipalId,
        auth: Option<&Verified>,
        handle: Id,
    ) -> Option<ExternalInstance> {
        for principal in [Some(actor), auth.and_then(Verified::read_home)]
            .into_iter()
            .flatten()
        {
            if let Some(home) = self.get(principal.0)
                && let Some(&target) = home.externals.get(&handle)
            {
                return Some(target);
            }
        }
        None
    }

    pub fn prepare_labels(
        &self,
        actor: PrincipalId,
        auth: Option<&Verified>,
        store: &mut Store,
    ) -> HostResult<()> {
        let mut labels = LabelStore::open(store)?;
        self.prepare_labels_with(actor, auth, store, &mut labels)
    }

    /// Registers the classes that a wish can bring into this event.
    pub(crate) fn prepare_labels_with(
        &self,
        actor: PrincipalId,
        auth: Option<&Verified>,
        store: &mut Store,
        labels: &mut LabelStore,
    ) -> HostResult<()> {
        let mut missing = Vec::new();
        let person = auth.and_then(Verified::read_home);
        for principal in [Some(actor), person].into_iter().flatten() {
            if let Some(home) = self.get(principal.0) {
                for label in home.classes.values() {
                    if class(labels, label.clone()).is_err() {
                        missing.push(label.clone());
                    }
                }
            }
        }
        if !missing.is_empty() {
            labels.write(store, |tx| {
                for label in missing {
                    tx.intern_class(label)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// The person whose Home answers the wishes that `own` does not.
    fn person(
        own: Option<&Snapshot>,
        auth: &Verified,
        plan: &ExecutablePlan,
        parts: &[lookups::Lookup],
    ) -> Option<PrincipalId> {
        let person = auth.read_home().filter(|_| auth.admits_read_home())?;
        plan.inputs
            .values()
            .filter_map(|i| i.wish.as_ref())
            .chain(parts.iter().map(|lookup| &lookup.wish))
            .filter(|w| w.source == WishSource::Home)
            .any(|w| own.is_none_or(|s| !s.exports(&w.name)))
            .then_some(person)
    }

    /// That person, with a Home that can be read now.
    fn fallback(
        &self,
        own: Option<&Snapshot>,
        auth: &Verified,
        plan: &ExecutablePlan,
        parts: &[lookups::Lookup],
    ) -> Option<(PrincipalId, Arc<Snapshot>)> {
        let person = Self::person(own, auth, plan, parts)?;
        let root = self.get(person.0)?;
        Some((person, root))
    }

    /// Designates the home that `plan` reads. `parts` holds what its parts look
    /// up for themselves, because they read with the authority of the page.
    pub fn attach(
        &self,
        actor: PrincipalId,
        verified: Option<&Verified>,
        plan: &ExecutablePlan,
        parts: &[lookups::Lookup],
        world: &mut World,
    ) -> WishInputs {
        self.report_misfits(world);
        if let Some(copied) = &self.copied
            && plan
                .inputs
                .values()
                .filter_map(|input| input.wish.as_ref())
                .chain(parts.iter().map(|lookup| &lookup.wish))
                .any(|wish| wish.source == WishSource::Home)
        {
            copied.refuse(commonfabric_core_store::binding::Refused::Missing("a home"));
        }
        let address = address(actor);
        let covered = verified.is_none_or(|v| v.covers(&actor.0));
        let waits = self.waits(actor.0);
        if waits && covered && verified.is_none_or(Verified::owner_metadata) {
            world.wishes.close(address, actor.0);
            return WishInputs::default();
        }
        // Only a directory lookup can establish that this principal has no
        // home yet. A missing snapshot or a refused export stays unavailable.
        if self.heads.get(actor.0).is_none()
            && verified.is_some_and(|auth| auth.unrestricted() && !auth.has_read_grant())
            && plan.inputs.values().any(|def| optional_home(plan, def))
            && matches!(
                self.snapshots.read().expect("home snapshots").get(&actor.0),
                Some(Home::Unregistered)
            )
        {
            world.wishes.no_root(address);
            return WishInputs {
                empty_home: true,
                ..Default::default()
            };
        }
        // A session that may not read the home does not learn whether it
        // offers something.
        let offers = match covered && !waits {
            true => self.find(actor.0),
            false => Offers::Unknown,
        };
        let nothing = matches!(offers, Offers::Nothing);
        let own = match offers {
            Offers::From(home) => Some(home),
            Offers::Nothing | Offers::Unknown => None,
        };
        if let Some(auth) = verified
            && let Some(person) = Self::person(own.as_deref(), auth, plan, parts)
        {
            let found = self.fallback(own.as_deref(), auth, plan, parts);
            let root = found.map(|(_, root)| root);
            let waits = root.is_none() && self.waits(person.0);
            if let Some(root) = &root {
                world.wishes.designate(
                    address,
                    Arc::new(SessionRoot {
                        root: root.clone(),
                        auth: auth.clone(),
                        direct: None,
                        reader: Some(person),
                    }),
                );
            } else if waits {
                world.wishes.close(address, person.0);
            }
            if root.is_some() || waits {
                return WishInputs {
                    root,
                    person: Some(person),
                    profile: own.map(|root| (address, root)),
                    ..Default::default()
                };
            }
        }
        if let Some(root) = own
            && verified.is_none_or(Verified::owner_metadata)
        {
            world.wishes.designate(address, root.clone());
            return WishInputs {
                root: Some(root),
                ..Default::default()
            };
        }
        if nothing {
            world.wishes.no_root(address);
        } else {
            world.wishes.unread(address);
        }
        WishInputs::default()
    }
}

/// An evaluator has one root per address. Where a pattern needs both homes,
/// resolve the profile's names as labeled query parameters and handler
/// arguments. Only absent names reach the person's root.
#[derive(Default)]
pub(crate) struct WishInputs {
    root: Option<Arc<Snapshot>>,
    local: Option<Arc<Snapshot>>,
    empty_home: bool,
    pub person: Option<PrincipalId>,
    profile: Option<([u8; 32], Arc<Snapshot>)>,
}

fn optional_home(plan: &ExecutablePlan, def: &InputDef) -> bool {
    def.wish
        .as_ref()
        .is_some_and(|w| w.source == WishSource::Home)
        && matches!(plan.types[def.ty.0 as usize], TypeDef::Optional { .. })
}

/// A wish has no value, and what needs it shows nothing.
#[derive(Debug)]
pub(super) struct WishRefused {
    /// How many milliseconds to wait before another attempt, if a space that
    /// the wish needs cannot be opened now.
    pub waits: Option<u32>,
}

impl std::fmt::Display for WishRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unavailable published export")
    }
}

impl std::error::Error for WishRefused {}

impl WishInputs {
    /// The person whose Home the session reads. There is none while that Home
    /// cannot be opened, because its labels are not known then.
    pub fn reader(&self) -> Option<PrincipalId> {
        self.root.as_ref().and(self.person)
    }

    /// Uses exactly the roots pinned during attachment, including a profile
    /// override of a delegated home. An explicit binding shadows the wish.
    pub(super) fn track(
        &self,
        roots: &Roots,
        actor: ActingSession,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        demand: &mut Demand,
        provider: bool,
    ) {
        use commonfabric_core_exec::eval::invalidation::ExportRevision;
        for (&input, def) in &plan.inputs {
            let Some(wish) = &def.wish else { continue };
            if policy.inputs.contains_key(&input) || (!provider && !demand.wishes.contains(&input))
            {
                continue;
            }
            let (space, source) = self.source(roots, actor, wish);
            if let Some(root) = source {
                demand.expiry.include(root.expiry(&wish.name, policy.time));
            }
            if provider || wish.source == WishSource::Home {
                demand.targets_read.insert(target(space, source, wish));
            }
            // Input IDs are local to a plan. Composed views bypass the
            // revision cache, so only the consumer owns binding positions.
            if provider {
                continue;
            }
            let revision = source.map(|root| ExportRevision {
                space,
                generation: root.generation,
                instance: root.policy.instance,
                plan: root.hash,
                export_rev: root.revisions.get(&wish.name).copied().unwrap_or_default(),
                loaded: root.loaded,
                authority: root.policy.position,
                roles: root.role_revision,
                clock: root.clock(&wish.name, policy.time),
            });
            demand.bindings.bind(input, revision);
        }
    }

    /// The space that a wish reads, and the root there that supplies it.
    fn source<'a>(
        &'a self,
        roots: &'a Roots,
        actor: ActingSession,
        wish: &WishSpec,
    ) -> ([u8; 32], Option<&'a Arc<Snapshot>>) {
        match wish.source {
            WishSource::Space => (roots.space, roots.local_root(actor)),
            WishSource::Home => {
                let root = self.home(&wish.name);
                let profile = self.profile.as_ref().map(|(_, profile)| profile);
                let person = match (root, profile) {
                    (Some(root), Some(profile)) if Arc::ptr_eq(root, profile) => actor.principal,
                    _ => self.person.unwrap_or(actor.principal),
                };
                (person.0, root)
            }
        }
    }

    /// The end of the period that the time inputs of the Home exports hold
    /// for, which the `selected` wishes of `plan` read.
    pub(crate) fn expiry(
        &self,
        plan: &ExecutablePlan,
        selected: impl Fn(&InputId) -> bool,
        time: u64,
    ) -> ProviderExpiry {
        let mut expiry = ProviderExpiry::default();
        for (input, def) in &plan.inputs {
            if let Some(wish) = &def.wish
                && wish.source == WishSource::Home
                && selected(input)
                && let Some(root) = self.home(&wish.name)
            {
                expiry.include(root.expiry(&wish.name, time));
            }
        }
        expiry
    }

    /// The home that supplies a wish for `name`: the profile where it exports
    /// the name, and otherwise the person's root.
    fn home(&self, name: &Text) -> Option<&Arc<Snapshot>> {
        self.profile
            .as_ref()
            .map(|(_, root)| root)
            .filter(|root| root.exports(name))
            .or(self.root.as_ref())
    }

    pub(crate) fn needs_binding(&self) -> bool {
        self.empty_home || self.profile.is_some()
    }

    pub fn bind(
        &self,
        plan: &VerifiedPlan,
        world: &mut World,
        caller: &Session,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        self.bind_selected(plan, world, caller, identity, labels, None)
    }

    /// Binds the `selected` wishes that the designated roots do not supply:
    /// refused ones, those of a viewer without a home, and those that a profile
    /// overrides. One without a value reads as unavailable (LANG-92). Without
    /// `selected`, the result is for a handler, which goes on without an optional
    /// wish that its caller may not read. The queries of a view still see that it
    /// is unavailable.
    pub(crate) fn bind_selected(
        &self,
        plan: &VerifiedPlan,
        world: &mut World,
        caller: &Session,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        selected: Option<&BTreeSet<InputId>>,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        let inputs = || {
            plan.inputs
                .iter()
                .filter(|(id, _)| selected.is_none_or(|ids| ids.contains(id)))
        };
        let mut values = BTreeMap::new();
        let mut withheld = vec![];
        // A versioned refusal takes precedence over the materializable
        // rows from the source. Do not fall back to a different supplier.
        for (&input, def) in inputs() {
            let Some(wish) = &def.wish else { continue };
            let supplier = match wish.source {
                WishSource::Space => self.local.as_ref(),
                WishSource::Home => self.home(&wish.name),
            };
            if !world.inputs.contains_key(&input)
                && supplier.is_some_and(|s| s.refused.contains(&wish.name))
            {
                let refused = Value::Reason(UnavailableReason::Refused);
                values.insert(input, Datum::new(refused, labels.public()));
            }
        }
        if self.empty_home {
            for (&input, def) in inputs() {
                if optional_home(plan.executable(), def) && !world.inputs.contains_key(&input) {
                    values.insert(input, Datum::new(Value::Undefined, labels.public()));
                }
            }
        } else if let Some((address, profile)) = &self.profile {
            let mut source = world.clone();
            source.wishes.designate(*address, profile.clone());
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let eval = Evaluator::new(plan, &source, caller, identity, &bindings, &authority);
            for (&input, def) in inputs() {
                if let Some(wish) = &def.wish
                    && wish.source == WishSource::Home
                    && !world.inputs.contains_key(&input)
                    && !values.contains_key(&input)
                    && profile.exports(&wish.name)
                {
                    // A handler does not run on an offer below its floor.
                    let optional = selected.is_some() && eval.optional_wish(input);
                    let value = checked(eval.as_view().looked_up(input, optional, labels))?;
                    values.insert(input, value);
                    if eval.optional_wish(input)
                        && let Some(label) = eval.withheld_wish(input, labels)
                    {
                        withheld.push((input, label));
                    }
                }
            }
        }
        if values.is_empty() {
            return Ok(values);
        }
        for (&id, query) in &plan.queries {
            for p in &query.parameters {
                if let ParameterSource::Input { input } = p.source
                    && let Some(value) = values.get(&input)
                {
                    world.query_parameters.insert((id, p.id), value.clone());
                }
            }
        }
        for (input, label) in withheld {
            if selected.is_none() {
                values.insert(input, Datum::new(Value::Undefined, label.clone()));
            }
            world.wishes.withhold(plan.hash(), input, label);
        }
        Ok(values)
    }
}

fn target(space: [u8; 32], source: Option<&Arc<Snapshot>>, wish: &WishSpec) -> Target {
    Target::Wish {
        space,
        instance: source.map(|root| root.policy.instance),
        name: wish.name.clone(),
    }
}

pub(crate) fn address(p: PrincipalId) -> [u8; 32] {
    wish::home_space(subject(p))
}

#[derive(Default)]
pub(super) struct Roots {
    pub space: [u8; 32],
    pub roles: SpaceRoles,
    pub homes: Homes,
    pub sessions: BTreeMap<SessionId, Verified>,
    pub standalone_redaction: Option<[u8; 32]>,
    pub(super) local: Arc<BTreeMap<[u8; 32], Arc<Snapshot>>>,
}

impl Roots {
    /// Which messages the browser of `actor` understands. This says nothing about
    /// what the person may read. No browser answers for a session that has ended.
    pub fn abilities(&self, actor: ActingSession) -> demand::Abilities {
        let session = self.sessions.get(&actor.id);
        session.map_or_else(Default::default, |session| demand::Abilities {
            parts: session.parts,
            computed_views: session.computed_views,
            computed_links: session.computed_links,
            looked_up_values: session.looked_up_values,
            computed_files: session.computed_files,
            removed_rows: session.removed_rows,
        })
    }
}

enum SnapshotRows {
    Dynamic {
        rows: Vec<ConfirmedRow>,
        lock: Option<Vec<u8>>,
    },
    Resident {
        root: Arc<image::Root>,
        reader: Box<Reader>,
        relations: BTreeSet<RelationId>,
        // The plan's defaults and the root's bound values for singletons that
        // have no row yet.
        defaults: Vec<ConfirmedRow>,
        classes: BTreeMap<u32, usize>,
    },
}

/// Maintains the exact class set used by delegated reads. Dropping the
/// final occurrence of a private class must also retire its access check.
fn class_counts(
    prior: Option<&Snapshot>,
    changed: Option<&[commonfabric_core_store::sequencer::RowKey]>,
    image: &image::Root,
    reader: &Reader,
    plan: &ExecutablePlan,
    relations: &BTreeSet<RelationId>,
) -> HostResult<BTreeMap<u32, usize>> {
    if let (
        Some(SnapshotRows::Resident {
            root,
            classes,
            relations: counted,
            ..
        }),
        Some(changed),
    ) = (prior.map(|s| &s.rows), changed)
        && counted == relations
    {
        let mut counts = classes.clone();
        for &(k, id) in changed {
            if k.lineage != plan.header.lineage || !relations.contains(&k.relation) {
                continue;
            }
            let row = |root: &image::Root| {
                let source = root.relation(k).ok_or("Unloaded relation")?;
                let row = source.slot(&id).and_then(|slot| source.unindexed_row(slot));
                HostResult::Ok(row.filter(|r| reader.visible(plan, k.relation, r)))
            };
            if let Some(old) = row(root)? {
                for id in row_classes(&old) {
                    let count = counts.get_mut(&id).ok_or("Missing class count")?;
                    *count -= 1;
                    if *count == 0 {
                        counts.remove(&id);
                    }
                }
            }
            if let Some(new) = row(image)? {
                for id in row_classes(&new) {
                    *counts.entry(id).or_default() += 1;
                }
            }
        }
        return Ok(counts);
    }
    let mut counts = BTreeMap::new();
    for row in world::rows(image, plan, reader.clone(), relations.iter().copied())? {
        for id in row_classes(&row.row) {
            *counts.entry(id).or_default() += 1;
        }
    }
    Ok(counts)
}

/// The relations that an export reads if its inputs have one of these columns.
fn reads_with<'a>(
    plan: &ExecutablePlan,
    id: ViewId,
    instances: impl Iterator<Item = &'a BTreeMap<InputId, FieldUse>> + Clone,
) -> BTreeSet<RelationId> {
    let inputs = &plan.views[&id].inputs;
    let mut reads = demand::collections(plan, inputs.iter().cloned());
    reads.extend(calls::read_by(plan, id));
    for dependency in demand::dependencies(plan, inputs.iter().cloned()) {
        if let ViewInput::Binding { input } = dependency {
            let columns = instances.clone().filter_map(|inputs| inputs.get(&input));
            reads.extend(columns.map(|f| f.relation));
        }
    }
    demand::include_targets(plan, &mut reads);
    reads
}

fn plan_exports_instance_handles(plan: &ExecutablePlan) -> bool {
    plan.interface.outputs.values().any(|output| {
        output
            .fields
            .values()
            .any(|f| commonfabric_core_exec::instances::contains_instance_handle(plan, f.ty.ty))
    })
}

fn collect_stored_refs(value: &commonfabric_core_store::schema::Value, out: &mut BTreeSet<Id>) {
    use commonfabric_core_store::schema::Value as Stored;
    match value {
        Stored::Ref(bytes) => {
            out.insert(Id::from_bytes(*bytes));
        }
        Stored::Record(fields) => {
            for field in fields.values() {
                collect_stored_refs(field, out);
            }
        }
        Stored::Union(_, Some(inner)) => collect_stored_refs(inner, out),
        Stored::Array(items) => {
            for item in items.iter().flatten() {
                collect_stored_refs(item, out);
            }
        }
        _ => {}
    }
}

/// Returns the instances that `handles` name, each under the handle that other
/// spaces have for it. `own` is the space itself if other spaces can read what its
/// root offers. They reach its own instances too.
fn resolve_external_map(
    store: &Store,
    handles: BTreeSet<Id>,
    own: Option<[u8; 32]>,
) -> HostResult<Arc<BTreeMap<Id, ExternalInstance>>> {
    if handles.is_empty() {
        return Ok(Arc::new(BTreeMap::new()));
    }
    let resolved = store.read(|s| {
        let handles: Vec<_> = handles.into_iter().collect();
        let mut out = s.external_instances(&handles)?;
        let Some(space) = own else {
            return Ok(out);
        };
        let rest: Vec<_> = handles
            .into_iter()
            .filter(|handle| !out.contains_key(handle))
            .collect();
        for instance in s.held_instances(&rest)? {
            let target = ExternalInstance { space, instance };
            out.insert(target.handle(), target);
        }
        Ok(out)
    })?;
    Ok(Arc::new(resolved))
}

fn snapshot_externals_from_rows(
    store: &Store,
    plan: &ExecutablePlan,
    rows: &[client::ConfirmedRow],
    own: Option<[u8; 32]>,
) -> HostResult<Arc<BTreeMap<Id, ExternalInstance>>> {
    if !plan_exports_instance_handles(plan) {
        return Ok(Arc::new(BTreeMap::new()));
    }
    let mut handles = BTreeSet::new();
    for entry in rows {
        let Some(def) = plan.relations.get(&entry.relation) else {
            continue;
        };
        for (&field, value) in &entry.row.fields {
            if def.fields.get(&FieldId(field)).is_some_and(|f| {
                commonfabric_core_exec::instances::contains_instance_handle(plan, f.ty.ty)
            }) {
                collect_stored_refs(value, &mut handles);
            }
        }
    }
    resolve_external_map(store, handles, own)
}

fn snapshot_externals_from_image(
    store: &Store,
    plan: &ExecutablePlan,
    image: &image::Root,
    own: Option<[u8; 32]>,
) -> HostResult<Arc<BTreeMap<Id, ExternalInstance>>> {
    if !plan_exports_instance_handles(plan) {
        return Ok(Arc::new(BTreeMap::new()));
    }
    let mut handles = BTreeSet::new();
    for (&relation, def) in &plan.relations {
        let handle_fields: Vec<u32> = def
            .fields
            .iter()
            .filter_map(|(&id, f)| {
                commonfabric_core_exec::instances::contains_instance_handle(plan, f.ty.ty)
                    .then_some(id.0)
            })
            .collect();
        if handle_fields.is_empty() {
            continue;
        }
        let Some(source) = image.relation(key(plan, relation)) else {
            continue;
        };
        for slot in source.slots() {
            let Some(row) = source.unindexed_row(slot) else {
                continue;
            };
            for &field in &handle_fields {
                if let Some(value) = row.fields.get(&field) {
                    collect_stored_refs(value, &mut handles);
                }
            }
        }
    }
    resolve_external_map(store, handles, own)
}

pub(crate) struct Snapshot {
    space: [u8; 32],
    generation: u64,
    role_revision: u64,
    pub(super) revisions: BTreeMap<Text, u64>,
    /// The batch at which the image was last loaded from the store.
    loaded: u64,
    pub(super) refused: BTreeSet<Text>,
    assets: Arc<PlanAssets>,
    hash: PlanHash,
    identity: SpaceIdentity,
    policy: BrowserPolicy,
    classes: BTreeMap<u32, Label>,
    externals: Arc<BTreeMap<Id, ExternalInstance>>,
    rows: SnapshotRows,
}

/// Whether `row` belongs to the dynamic Home of `person` that `policy` names.
fn of_home(
    plan: &ExecutablePlan,
    relation: RelationId,
    policy: &BrowserPolicy,
    person: PrincipalId,
    row: &image::Row,
) -> bool {
    let scope = plan.relations[&relation].scope;
    if calls::caller(plan, relation).is_some() {
        return calls::belongs(scope, row, &policy.instance, person);
    }
    let partition = match scope {
        Scope::PerSpace => 0,
        _ => policy.partition,
    };
    row.owner == crate::directory::application::owner(policy.instance, person.0, scope)
        && row.partition == partition
}

/// A session can know that a call was made without being able to read its
/// result. Keep the distinction when a wish uses the session's view of a root.
fn unread_calls(
    plan: &ExecutablePlan,
    rows: &[ConfirmedRow],
    outside: &BTreeSet<u32>,
) -> BTreeMap<RowKey, bool> {
    if outside.is_empty() || !calls::any(plan) {
        return BTreeMap::new();
    }
    let states = rows
        .iter()
        .filter(|r| calls::caller(plan, r.relation).is_some())
        .map(|ConfirmedRow { relation, row }| {
            let id = Id::from_bytes(row.id);
            (
                RowKey {
                    relation: *relation,
                    id,
                },
                calls::classes(row),
            )
        });
    let states = BTreeMap::from_iter(states);
    calls::unread(states.iter(), outside)
}

/// A dynamic Home has no configured installation to bind its reader policies.
/// Keep those class numbers local to this snapshot, beyond the row classes.
fn dynamic_classes(
    plan: &ExecutablePlan,
    actor: PrincipalId,
    labels: &LabelStore,
    policy: &mut BrowserPolicy,
    rows: &[ConfirmedRow],
) -> HostResult<BTreeMap<u32, Label>> {
    policy.bindings.clear();
    policy.floors.clear();
    let mut classes = table(labels, policy, rows)?;
    let name = subject(actor);
    for (&id, def) in &plan.policies {
        // A missing roster leaves the policy unresolved at the read.
        let Ok(shape) = confidentiality(def, &name) else {
            continue;
        };
        let class = if shape == Label::default() {
            0
        } else {
            let class = labels.next_class(policy.bindings.len())?;
            classes.insert(class, shape);
            class
        };
        policy.bindings.insert(id, class);
        let floors = checked(integrity_floor(&def.integrity, &name))?;
        if !floors.is_empty() {
            policy.floors.insert(id, floors);
        }
    }
    Ok(classes)
}

impl Snapshot {
    /// Binds the dynamic Home to the same sequenced image as local readers.
    pub(super) fn dynamic(
        core: &commonfabric_core_exec::space_instance::SpaceInstance,
        root: Instance,
        assets: Arc<PlanAssets>,
        image: &mut MemoryImage,
        dependencies: &engine::Dependencies,
    ) -> HostResult<Option<Arc<Self>>> {
        let store = core.store();
        let id = core.space_id();
        // Directory-created instances bind inputs from the saved lock
        // and the instance table, including values supplied at creation.
        let labels = LabelStore::open(store)?;
        let plan = assets.entries[&root.plan].installed.verified().executable();
        let actor = PrincipalId(id);
        let mut policy = BrowserPolicy {
            instance: *root.id.as_bytes(),
            position: labels.position(),
            partition: partition(actor),
            ..Default::default()
        };
        let lock = core.instance_lock(root.lineage, root.plan)?;
        let relations = plan
            .relations
            .iter()
            .filter_map(|(&id, def)| (def.scope != Scope::PerSession).then_some(id))
            .collect();
        world::promote(dependencies, image, store, plan, relations)?;
        let bindings = store.read(|s| s.bindings(root.id))?;
        let mut rows = Vec::new();
        for (&relation, def) in &plan.relations {
            if def.scope == Scope::PerSession {
                continue;
            }
            let source = image
                .sequenced()
                .relation(key(plan, relation))
                .ok_or("Missing Home relation")?;
            for slot in source.slots() {
                let header =
                    calls::header(plan, relation, source, slot).ok_or("Missing Home row")?;
                if of_home(plan, relation, &policy, actor, &header) {
                    rows.push(confirmed_row(
                        relation,
                        source.unindexed_row(slot).ok_or("Unreadable Home row")?,
                    ));
                }
            }
        }
        if crate::directory::application::bind_inputs(
            plan,
            lock.as_deref(),
            &mut policy,
            &bindings,
            &mut rows,
            &labels.dictionary().public(),
        )
        .is_none()
            || !role(actor, &SpaceRoles::new(store.members())).is_some_and(Role::can_read)
        {
            return Ok(None);
        }
        let pos = image.sequenced().positions();
        let classes = dynamic_classes(plan, actor, &labels, &mut policy, &rows)?;
        let externals = snapshot_externals_from_rows(store, plan, &rows, Some(id))?;
        let snapshot = Snapshot {
            space: id,
            generation: pos.generation,
            role_revision: 0,
            refused: BTreeSet::new(),
            // The revisions already hold the batch of this load.
            loaded: 0,
            revisions: plan
                .interface
                .outputs
                .values()
                .map(|o| (o.name.current.clone(), pos.batch))
                .collect(),
            assets,
            hash: root.plan,
            identity: store.space_identity()?,
            classes,
            externals,
            policy,
            rows: SnapshotRows::Dynamic { rows, lock },
        };
        Ok(Some(Arc::new(snapshot)))
    }

    pub(super) fn instance(&self) -> [u8; 32] {
        self.policy.instance
    }

    pub(super) fn lineage(&self) -> LineageId {
        self.assets.entries[&self.hash]
            .installed
            .verified()
            .header
            .lineage
    }

    #[cfg(test)]
    pub(crate) fn asset(&self) -> &Arc<crate::plans::verified::PlanAsset> {
        &self.assets.entries[&self.hash]
    }

    pub(super) fn matches(&self, root: &Instance) -> bool {
        self.hash == root.plan && self.policy.instance == *root.id.as_bytes()
    }

    /// A dynamic Home owns only a subset of each shared relation. Refresh
    /// its bound rows by the sequencer's net keys before publishing the cut.
    pub(super) fn advance(
        &self,
        space: [u8; 32],
        store: &Store,
        image: &image::Root,
        labels: &LabelStore,
        changed: &[commonfabric_core_store::sequencer::RowKey],
    ) -> HostResult<Option<Self>> {
        let SnapshotRows::Dynamic { rows, lock } = &self.rows else {
            return Ok(None);
        };
        let plan = self.assets.entries[&self.hash]
            .installed
            .verified()
            .executable();
        let instance = self.policy.instance;
        let mut policy = self.policy.clone();
        policy.position = labels.position();
        let mut rows = rows.clone();
        let mut updated = false;
        for &(key, id) in changed {
            if key.lineage != plan.header.lineage {
                continue;
            }
            if !plan.relations.contains_key(&key.relation) {
                continue;
            }
            let Some(source) = image.relation(key) else {
                continue;
            };
            let row = source
                .slot(&id)
                .and_then(|slot| source.unindexed_row(slot))
                .filter(|row| of_home(plan, key.relation, &policy, PrincipalId(space), row));
            if let Some(index) = rows
                .iter()
                .position(|e| e.relation == key.relation && e.row.id == id)
            {
                rows.remove(index);
                updated = true;
            }
            if let Some(row) = row {
                rows.push(confirmed_row(key.relation, row));
                updated = true;
            }
        }
        let bindings = store.read(|s| s.bindings(Id::from_bytes(instance)))?;
        crate::directory::application::bind_inputs(
            plan,
            lock.as_deref(),
            &mut policy,
            &bindings,
            &mut rows,
            &labels.dictionary().public(),
        )
        .ok_or("Missing Home bindings")?;
        let mut revisions = self.revisions.clone();
        if updated {
            revisions
                .values_mut()
                .for_each(|rev| *rev = image.positions().batch);
        }
        Ok(Some(Self {
            space,
            generation: image.positions().generation,
            role_revision: self.role_revision,
            revisions,
            loaded: self.loaded,
            refused: self.refused.clone(),
            assets: self.assets.clone(),
            hash: self.hash,
            identity: store.space_identity()?,
            classes: dynamic_classes(plan, PrincipalId(space), labels, &mut policy, &rows)?,
            externals: snapshot_externals_from_rows(store, plan, &rows, Some(space))?,
            policy,
            rows: SnapshotRows::Dynamic {
                rows,
                lock: lock.clone(),
            },
        }))
    }

    fn directory(&self) -> Option<(&install::DirectoryInputs, PrincipalId)> {
        let SnapshotRows::Resident { reader, .. } = &self.rows else {
            return None;
        };
        Some((reader.selection.directory.as_ref()?, reader.principal))
    }

    // An ambient input can change between publications. The most recent
    // boundary advances when any one of the export's time buckets advances.
    fn clock(&self, name: &Text, now: u64) -> u64 {
        let plan = wish::Root::plan(self);
        let Some((id, _)) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| &o.name.current == name)
        else {
            return 0;
        };
        plan.views[id]
            .inputs
            .iter()
            .map(|input| match input {
                ViewInput::NextExpiry { .. } => now,
                _ => input.period().map_or(0, |period| now - now % period),
            })
            .chain(
                self.directory()
                    .map(|(directory, _)| directory.reference_clock(now)),
            )
            .max()
            .unwrap_or_default()
    }

    /// The end of the period that the time inputs of the export `name` hold
    /// for.
    fn expiry(&self, name: &Text, now: u64) -> ProviderExpiry {
        let plan = wish::Root::plan(self).executable();
        let export = plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| &o.name.current == name);
        let mut expiry = ProviderExpiry::views(plan, export.map(|(id, _)| id), now);
        if let Some((directory, _)) = self.directory() {
            expiry.include(directory.reference_expiry(now));
        }
        expiry
    }

    pub(crate) fn exports(&self, name: &Text) -> bool {
        wish::Root::plan(self)
            .interface
            .outputs
            .values()
            .any(|o| &o.name.current == name)
    }
}

impl wish::Root for Snapshot {
    fn refused(&self, name: &Text) -> bool {
        self.refused.contains(name)
    }

    fn plan(&self) -> VerifiedPlan<'_> {
        self.assets.entries[&self.hash].installed.verified()
    }
    fn identity(&self) -> &SpaceIdentity {
        &self.identity
    }
    fn materialize(
        &self,
        session: &Session,
        labels: &mut LabelDictionary,
    ) -> Result<World, Refusal> {
        let time = session
            .event_time()
            .try_into()
            .map_err(|_| Refusal::Refused)?;
        self.read_for(session, time, labels, |_| true)
    }

    fn handle(&self, reader: [u8; 32], id: Id) -> Id {
        let target = self
            .externals
            .get(&id)
            .copied()
            .unwrap_or(ExternalInstance {
                space: self.space,
                instance: id,
            });
        if target.space == reader {
            return target.instance;
        }
        let handle = target.handle();
        if self.externals.contains_key(&handle) {
            handle
        } else {
            id
        }
    }
}

impl Snapshot {
    fn read_for(
        &self,
        session: &Session,
        time: u64,
        labels: &mut LabelDictionary,
        admits: impl Fn(&FactoredLabel) -> bool,
    ) -> Result<World, Refusal> {
        let plan = self.plan();
        let inputs = self
            .directory()
            .map(|(directory, reader)| {
                directory
                    .for_wishes(&plan, reader, time, &admits)
                    .map(|selected| (selected, reader))
            })
            .transpose()
            .map_err(|_| Refusal::Refused)?;
        let mut classes = BTreeMap::from([(0, labels.public())]);
        let mut outside = BTreeSet::new();
        for (&id, label) in &self.classes {
            let mut shape = FactoredLabel::try_from(label.clone()).map_err(|_| Refusal::Refused)?;
            if !admits(&shape) {
                outside.insert(id);
                shape = crate::directory::application::nobody()
                    .try_into()
                    .map_err(|_| Refusal::Refused)?;
            }
            classes.insert(id, labels.intern(shape).map_err(|_| Refusal::Refused)?);
        }
        let mut policy = self.policy.clone();
        policy.time = time;
        let rows = match &self.rows {
            SnapshotRows::Dynamic { rows, .. } => rows.clone(),
            SnapshotRows::Resident {
                root,
                reader,
                relations,
                defaults,
                ..
            } => {
                let mut rows = world::rows(
                    root,
                    &plan,
                    reader.as_ref().clone(),
                    relations.iter().copied(),
                )
                .map_err(|_| Refusal::Refused)?;
                rows.extend(defaults.iter().cloned());
                if let Some((directory, _)) = &inputs {
                    directory
                        .bind(&plan, &policy, &mut rows)
                        .map_err(|_| Refusal::Refused)?;
                }
                rows
            }
        };
        let unread = unread_calls(&plan, &rows, &outside);
        let complete = |relation| match &self.rows {
            SnapshotRows::Dynamic { .. } => true,
            SnapshotRows::Resident { relations, .. } => relations.contains(&relation),
        };
        let missing = client::MissingTarget::Gone {
            loaded: &complete,
            reader: session.clearance(),
        };
        let mut world = client::materialize_with(&policy, &plan, rows, labels, &classes, missing)?;
        if let Some((directory, reader)) = &inputs {
            directory
                .apply_references(&plan, *reader, &mut world, labels)
                .map_err(|_| Refusal::Refused)?;
        }
        world.unread_states = unread.into();
        Ok(world)
    }
}

/// Sessions of one person share the rows of a root. A read grant can allow a
/// different set of labels on each session, even when both can read the space.
struct SessionRoot {
    root: Arc<Snapshot>,
    auth: Verified,
    direct: Option<PrincipalId>,
    reader: Option<PrincipalId>,
}

impl wish::Root for SessionRoot {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.root.plan()
    }
    fn identity(&self) -> &SpaceIdentity {
        self.root.identity()
    }
    fn refused(&self, name: &Text) -> bool {
        self.root.refused(name)
    }
    fn handle(&self, reader: [u8; 32], id: Id) -> Id {
        self.root.handle(reader, id)
    }

    fn materialize(
        &self,
        session: &Session,
        labels: &mut LabelDictionary,
    ) -> Result<World, Refusal> {
        let time = session
            .event_time()
            .try_into()
            .map_err(|_| Refusal::Refused)?;
        let admits = local_admission(
            &self.auth,
            self.direct,
            self.reader,
            self.root.policy.position,
            time,
        );
        self.root.read_for(session, time, labels, |shape| {
            admits(shape).unwrap_or(false)
        })
    }
}

impl Roots {
    /// RULING-PENDING(CLIENT-89) A routed delivery requires its verified session.
    pub(super) fn projection<'a>(
        &'a self,
        actor: ActingSession,
        viewer: &'a str,
    ) -> HostResult<impl Fn(&Label) -> Label + 'a> {
        let authority = self.sessions.get(&actor.id);
        let secret = self.standalone_redaction.as_ref();
        if authority.is_none() && secret.is_none() {
            return Err("Missing delivery authority".into());
        }
        Ok(move |label: &Label| match authority {
            Some(auth) => auth.redact(label.clone()),
            None => crate::lifecycle::chain::redact_for_viewer(
                label.clone(),
                viewer,
                None,
                secret.expect("standalone deployment"),
            ),
        })
    }

    /// The person whom the session reads for, if the person may read the space.
    pub(super) fn reader(&self, actor: ActingSession) -> Option<PrincipalId> {
        let person = self.sessions.get(&actor.id)?.reader(&self.space)?;
        let auth = self.sessions.get(&actor.id)?;
        (role(person, &self.roles)?.can_read() && auth.admits_read_space(&self.roles))
            .then_some(person)
    }

    /// How a page or a handler of this space reads it for a session, if it may. A
    /// stated bound does not limit the session's own role here. The server checks the
    /// bound when it sends something, and what a handler writes stays in the space
    /// (IDENT-17).
    pub(super) fn access(&self, actor: ActingSession) -> Option<SpaceAccess> {
        let auth = self.sessions.get(&actor.id);
        let for_person = auth.is_some_and(|auth| auth.live(crate::lifecycle::now()).is_ok())
            && self.reader(actor).is_some();
        let access = SpaceAccess::new(role(actor.principal, &self.roles), for_person)?;
        Some(match auth {
            Some(auth) => access.with_role(Some(auth.cap())),
            None => access,
        })
    }

    /// The labels that the session's profile or the person whom it reads for may
    /// read here (IDENT-24). A handler keeps the profile's own authority.
    /// The other person's authority always comes with the grant's limit.
    pub(super) fn admits(
        &self,
        actor: ActingSession,
        labels: &LabelStore,
        time: u64,
    ) -> impl Fn(&FactoredLabel) -> bool + use<> {
        let own = crate::describe::clearance_at(actor.principal, labels, time, None);
        let granted = self.reader(actor).map(|person| {
            let grant = self.sessions[&actor.id].reading_as(person, self.space, &self.roles);
            let principal = commonfabric_core_kernel::make_principal(time, &grant.facts);
            commonfabric_core_kernel::Clearance::new(
                &principal,
                &[],
                labels.position(),
                grant.limit.as_ref(),
            )
        });
        move |label| own.allows(label) || granted.as_ref().is_some_and(|c| c.allows(label))
    }

    /// Whether the session may know of an instance.
    pub(super) fn sees(
        &self,
        actor: ActingSession,
        store: &Store,
        labels: &LabelStore,
        instance: Id,
    ) -> bool {
        self.visibility(actor, store, labels, instance)
            .unwrap_or(false)
    }

    /// An unreadable existence label leaves visibility unknown. A page deciding
    /// whether it may open a part needs to distinguish that from a denial.
    pub(super) fn visibility(
        &self,
        actor: ActingSession,
        store: &Store,
        labels: &LabelStore,
        instance: Id,
    ) -> Option<bool> {
        self.admits_instance(actor, labels, store.instance_label(instance).ok()?)
    }

    /// Checks the same instance visibility against the snapshot of a writer turn.
    pub(super) fn sees_in(
        &self,
        actor: ActingSession,
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        labels: &LabelStore,
        instance: Id,
    ) -> bool {
        snapshot
            .instance_label(instance)
            .ok()
            .and_then(|class| self.admits_instance(actor, labels, class))
            .unwrap_or(false)
    }

    fn admits_instance(
        &self,
        actor: ActingSession,
        labels: &LabelStore,
        class: Option<commonfabric_core_store::LabelClassId>,
    ) -> Option<bool> {
        let Some(class) = class else {
            return Some(true);
        };
        let label = labels.dictionary().resolve(labels.label(class)?).ok()?;
        let auth = self.sessions.get(&actor.id);
        let permits = |reader, limit: Option<ReadLimit>| {
            crate::describe::clearance(reader, labels, limit.as_ref()).allows(label)
        };
        Some(
            permits(actor.principal, self.limit(actor))
                || self.reader(actor).is_some_and(|person| {
                    permits(
                        person,
                        auth.and_then(|auth| {
                            auth.reading_as(person, self.space, &self.roles).limit
                        }),
                    )
                }),
        )
    }

    /// Checks an input of a wrapper under each person's own clearance and
    /// read bound. A grant cannot widen the session's own clearance (IDENT-24).
    pub(super) fn path_reader(
        &self,
        actor: ActingSession,
        time: u64,
    ) -> crate::resolve::PathReader<'_> {
        let person = self.current_person(actor);
        let grant = self.reader(actor);
        let auth = self.sessions.get(&actor.id);
        let admits = move |person| {
            let limit = self.limit(actor);
            Box::new(move |label: &Label, labels: &LabelStore| {
                FactoredLabel::try_from(label.clone()).is_ok_and(|shape| {
                    if let Some(auth) = auth.filter(|a| a.has_read_grant()) {
                        let direct = self.direct_reader(actor, auth).filter(|p| *p == person);
                        return check_local_shapes(
                            auth,
                            direct,
                            grant.filter(|p| *p == person),
                            labels,
                            time,
                            std::iter::once(Some(&shape)),
                        )
                        .is_ok();
                    }
                    crate::describe::clearance_at(person, labels, time, limit.as_ref())
                        .allows(&shape)
                })
            })
        };
        let mut reader = crate::resolve::PathReader::new(subject(person), admits(person));
        if let Some(owner) = grant.filter(|p| *p != person) {
            reader = reader.with_grant(subject(owner), admits(owner));
        }
        reader
    }

    /// The person whom a policy names as the current one: the actor, or the person
    /// that the session reads for if the actor may not read here.
    fn current_person(&self, actor: ActingSession) -> PrincipalId {
        let auth = self.sessions.get(&actor.id);
        if role(actor.principal, &self.roles).is_some_and(Role::can_read)
            && auth.is_none_or(|auth| auth.admits_space(&self.roles))
        {
            return actor.principal;
        }
        self.reader(actor).unwrap_or(actor.principal)
    }

    /// The people whose access the requests of a page can have.
    pub(super) fn askers(&self, actor: ActingSession) -> Askers {
        let session = self.sessions.get(&actor.id);
        Askers::of(
            actor.principal,
            session,
            self.space,
            self.roles.clone(),
            None,
        )
    }

    pub(super) fn can_read(&self, actor: ActingSession) -> bool {
        self.sessions
            .get(&actor.id)
            .is_none_or(|auth| auth.live(crate::lifecycle::now()).is_ok())
            && (role(actor.principal, &self.roles).is_some_and(Role::can_read)
                && self
                    .sessions
                    .get(&actor.id)
                    .is_none_or(|auth| auth.admits_space(&self.roles))
                || self.reader(actor).is_some())
    }

    pub(super) fn read_facts(
        &self,
        actor: ActingSession,
        plan: &ExecutablePlan,
        parts: impl FnOnce() -> Vec<lookups::Lookup>,
        policy: &mut BrowserPolicy,
    ) {
        let Some(auth) = self.sessions.get(&actor.id) else {
            return;
        };
        if plan.reads_membership()
            && auth.cap().can_read()
            && auth.live(crate::lifecycle::now()).is_ok()
        {
            policy.space_members = self.roles.participants(actor.principal).unwrap_or_default();
        }
        if let Some(person) = self.reader(actor).or_else(|| {
            auth.read_home()?;
            self.homes
                .fallback(
                    self.homes.get(actor.principal.0).as_deref(),
                    auth,
                    plan,
                    &parts(),
                )
                .map(|(p, _)| p)
        }) {
            policy.access.granted = Some(auth.reading_as(person, self.space, &self.roles));
        }
    }

    /// The limit that the session states for what it reads here.
    pub(super) fn limit(&self, actor: ActingSession) -> Option<ReadLimit> {
        self.sessions.get(&actor.id)?.limit(self.space, &self.roles)
    }

    // A grant for the home must never enlarge access to the consumer's
    // local rows. Check those labels before adding the home fact to a query.
    pub(super) fn check_local(
        &self,
        actor: ActingSession,
        labels: &LabelStore,
        classes: impl Iterator<Item = u32>,
    ) -> HostResult<()> {
        self.check_shapes(
            actor,
            labels,
            classes
                .filter(|&id| id != 0)
                .map(|id| labels.class_shape(id)),
        )
    }

    /// Whether this session also reads for another person.
    pub(super) fn has_read_grant(&self, actor: ActingSession) -> bool {
        let auth = self.sessions.get(&actor.id);
        auth.is_some_and(|auth| auth.has_read_grant())
    }

    fn direct_reader(&self, actor: ActingSession, auth: &Verified) -> Option<PrincipalId> {
        (auth.covers(&self.space)
            && auth.cap().can_read()
            && auth.admits_space(&self.roles)
            && role(actor.principal, &self.roles).is_some_and(Role::can_read))
        .then_some(actor.principal)
    }

    /// Checks the rows of `projection` against the limits of the session. A
    /// state of a call outside them is no reason to refuse the other rows. The
    /// evaluations of this session do not find it.
    pub(super) fn check_projection(
        &self,
        actor: ActingSession,
        labels: &LabelStore,
        projection: &mut world::Projection,
    ) -> HostResult<()> {
        projection.world.unread_states = Default::default();
        if !self.has_read_grant(actor) {
            return Ok(());
        }
        self.check_local(actor, labels, projection.row_classes().into_iter())?;
        let states = projection.states.values();
        let used: BTreeSet<_> = states.flat_map(|c| [c.existence, c.output]).collect();
        let outside: BTreeSet<_> = (used.into_iter())
            .filter(|&id| {
                self.check_local(actor, labels, std::iter::once(id))
                    .is_err()
            })
            .collect();
        projection.world.unread_states = calls::unread(projection.states.iter(), &outside).into();
        Ok(())
    }

    pub(super) fn check_shapes<'a>(
        &self,
        actor: ActingSession,
        labels: &LabelStore,
        shapes: impl Iterator<Item = Option<&'a FactoredLabel>>,
    ) -> HostResult<()> {
        let Some(auth) = self.sessions.get(&actor.id).filter(|v| v.has_read_grant()) else {
            return Ok(());
        };
        check_local_shapes(
            auth,
            self.direct_reader(actor, auth),
            self.reader(actor),
            labels,
            crate::lifecycle::now() / 1000,
            shapes,
        )
    }

    /// Releases session-specific roots and wished values before cache admission.
    pub(super) fn detach(plan: &ExecutablePlan, world: &mut World) {
        world.wishes = Default::default();
        Self::clear_wish_parameters(plan, world);
    }

    /// Removes the values and reasons of the last read, so that a wish shows
    /// what its source offers now.
    fn clear_wish_parameters(plan: &ExecutablePlan, world: &mut World) {
        world.query_parameters.retain(|(id, param), _| {
            !plan.queries[id].parameters.iter().any(|p| {
                let ParameterSource::Input { input } = p.source else {
                    return false;
                };
                p.id == *param && plan.inputs[&input].wish.is_some()
            })
        });
    }

    pub fn attach(
        &self,
        actor: ActingSession,
        plan: &ExecutablePlan,
        world: &mut World,
    ) -> WishInputs {
        Self::clear_wish_parameters(plan, world);
        self.designate(actor, plan, world)
    }

    /// The main page of this space as the session reads it: with its own role, or
    /// for the person who lets it read as that person (IDENT-24). A limit that the
    /// readers of the space exceed leaves none (IDENT-17), as it does for a page.
    pub(super) fn local_root(&self, actor: ActingSession) -> Option<&Arc<Snapshot>> {
        let auth = self.sessions.get(&actor.id);
        self.local
            .get(&actor.principal.0)
            .filter(|_| auth.is_none_or(|auth| auth.admits_space(&self.roles)))
            .or_else(|| self.local.get(&self.reader(actor)?.0))
    }

    /// What the Homes that a page of this session can read offer now.
    pub(super) fn home_offers(&self, actor: ActingSession) -> [Option<Arc<Snapshot>>; 2] {
        let person = self.sessions.get(&actor.id).and_then(Verified::read_home);
        [Some(actor.principal), person].map(|id| self.homes.get(id?.0))
    }

    /// Whether a Home published another snapshot while a page was loading.
    pub(super) fn offers_changed(
        &self,
        actor: ActingSession,
        before: &[Option<Arc<Snapshot>>; 2],
    ) -> bool {
        before
            .iter()
            .zip(self.home_offers(actor))
            .any(|(old, now)| old.as_ref().map(Arc::as_ptr) != now.as_ref().map(Arc::as_ptr))
    }

    /// Attaches the roots that a part reads. Parameters that the page has bound
    /// stay as they are.
    fn designate(
        &self,
        actor: ActingSession,
        plan: &ExecutablePlan,
        world: &mut World,
    ) -> WishInputs {
        world.wishes.reset(self.space);
        let local = self.local_root(actor).cloned();
        if let Some(root) = &local {
            let source: Arc<dyn wish::Root> = match self.sessions.get(&actor.id) {
                Some(auth) if auth.has_read_grant() || auth.bounded() => Arc::new(SessionRoot {
                    root: root.clone(),
                    auth: auth.clone(),
                    direct: self.direct_reader(actor, auth),
                    reader: self.reader(actor),
                }),
                _ => root.clone(),
            };
            world.wishes.designate(self.space, source);
        } else {
            world.wishes.no_root(self.space);
        }
        let mut inputs = self.homes.attach(
            actor.principal,
            self.sessions.get(&actor.id),
            plan,
            &[],
            world,
        );
        inputs.local = local;
        inputs
    }

    /// Supplies the wishes `open` of a part, which its page does not bind, and
    /// records what they read.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn look_up(
        &self,
        actor: ActingSession,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        world: &mut World,
        session: &commonfabric_core_exec::cfc::Session,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        time: u64,
        demand: &mut Demand,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        let homes = self.designate(actor, part, world);
        for id in open {
            if let Some(wish) = &part.inputs[id].wish {
                let (space, source) = homes.source(self, actor, wish);
                demand.targets_read.insert(target(space, source, wish));
                if let Some(root) = source {
                    demand.expiry.include(root.expiry(&wish.name, time));
                }
            }
        }
        homes.bind_selected(part, world, session, identity, labels, Some(open))
    }
}

impl BrowserBindings {
    pub(super) fn install_roots(&mut self, store: &mut Store) -> HostResult<()> {
        store.prepare_instances()?;
        let mut instances = Vec::new();
        let mut rows = Vec::new();
        for (&hash, asset) in self.assets.installed_plans() {
            let lineage = asset.installed.verified().header.lineage;
            let Some(state) = self.configured_state(lineage) else {
                continue;
            };
            let instance = Instance {
                id: Id::from_bytes(state.owner),
                plan: hash,
                lineage,
                owner: None,
            };
            let plan = asset.installed.verified().executable();
            if !plan.interface.collection_defaults.is_empty()
                && store.read(|s| s.instance(instance.id))?.is_none()
            {
                rows.extend(commonfabric_core_exec::space_instance::collection_defaults(
                    store,
                    instance,
                    plan,
                    0,
                    |_, relation| state.rows.iter().any(|row| row.relation == relation.0),
                )?);
            }
            instances.push(instance);
        }
        self.roots.roles = self.roots.roles.clone().with_members(store.members());
        let owner = store.root_founder()?;
        let roots = instances
            .iter()
            .filter(|row| self.assets.root(row.plan).is_some())
            .collect::<Vec<_>>();
        // A space that wakes usually holds all of this already.
        if rows.is_empty() && store.roots_installed(owner, &instances)? {
            return Ok(());
        }
        store.write(|w| {
            let new = w.initialize_root(owner)?;
            for instance in &instances {
                w.install_root_candidate(*instance)?;
            }
            for (key, row) in rows {
                w.upsert(key, &row)?;
            }
            if new
                && self.directory_instances.is_none()
                && owner.is_some()
                && let [root] = roots.as_slice()
            {
                w.set_root(Some(root.id))?
            }
            Ok(())
        })?;
        Ok(())
    }

    pub(super) fn resolve_root(&self, store: &Store, bytes: &[u8]) -> HostResult<Instance> {
        let row = if bytes.is_empty() {
            store.read_accounted(|s| s.root_instance())?
        } else {
            let id = Id::from_bytes(bytes.try_into()?);
            store.read_accounted(|s| s.instance(id))?
        };
        row.filter(|row| {
            row.owner.is_none()
                && self.assets.root(row.plan).is_some()
                && self
                    .installations
                    .get(row.id.as_bytes())
                    .is_some_and(|state| state.lineage == row.lineage)
        })
        .ok_or_else(|| "Unknown instance".into())
    }

    pub(super) fn root_required(&self) -> bool {
        self.publication.tracks_exports()
            || self.principals.contains(&PrincipalId(self.roots.space))
            || self
                .assets
                .installed_plans()
                .any(|(_, asset)| asset.wishes().any(|wish| wish.source == WishSource::Space))
    }

    /// The relations that an export reads for any instance of its pattern.
    pub(super) fn export_reads(&self, plan: &ExecutablePlan, id: ViewId) -> BTreeSet<RelationId> {
        let instances = self.installations.values();
        let same = instances.filter(|s| s.lineage == plan.header.lineage);
        reads_with(plan, id, same.map(|s| &s.inputs))
    }

    fn latest_write(&self, plan: &ExecutablePlan, reads: &BTreeSet<RelationId>) -> u64 {
        reads
            .iter()
            .filter_map(|&r| self.revisions.get(&key(plan, r)))
            .copied()
            .max()
            .unwrap_or_default()
    }

    /// Reads the space's root, unless this build refuses its plan. Such a root
    /// publishes nothing.
    pub(super) fn published_root(&self, store: &Store) -> HostResult<Option<Instance>> {
        let root = store.read(|s| s.root_instance())?;
        Ok(root.filter(|root| !self.assets.refused.contains_key(&root.plan)))
    }

    pub(super) fn promote_exports(
        &self,
        store: &Store,
        image: &mut MemoryImage,
        plan: &ExecutablePlan,
        instance: [u8; 32],
    ) -> HostResult<()> {
        let relations = self.export_relations(plan, instance, plan.interface.outputs.keys())?;
        world::promote(
            &self.publication.dependencies,
            image,
            store,
            plan,
            relations,
        )
    }

    /// The relations that some exports of an instance read, and those of its inputs.
    pub(super) fn export_relations<'a>(
        &self,
        plan: &ExecutablePlan,
        instance: [u8; 32],
        exports: impl IntoIterator<Item = &'a ViewId>,
    ) -> HostResult<BTreeSet<RelationId>> {
        let state = self.installations.get(&instance);
        let inputs = &state.ok_or("Missing export provider")?.inputs;
        // A page asks this for each instance that it shows, so the other
        // instances of the space are not searched.
        let mut relations = exports
            .into_iter()
            .flat_map(|&id| reads_with(plan, id, std::iter::once(inputs)))
            .collect::<BTreeSet<_>>();
        relations.extend(inputs.values().map(|f| f.relation));
        Ok(relations)
    }

    /// Offers what the root of the space exports at this commit. The rows that
    /// the exports read can be missing in the image, for example if the instance
    /// has just become the root, or if a page looks something up in the space for
    /// the first time. They are loaded here, so `image` has to be at the position
    /// of `store`.
    pub(super) fn publish_roots(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        image: &mut MemoryImage,
        changed: Option<&[commonfabric_core_store::sequencer::RowKey]>,
    ) -> HostResult<()> {
        if !self.root_required() {
            return Ok(());
        }
        let previous = std::mem::take(&mut self.roots.local);
        let home = self.principals.contains(&PrincipalId(self.roots.space));
        let Some(instance) = self.published_root(store)? else {
            // A row producer can publish before a local root is designated.
            // Invalidate its artifacts even when there is no root to attach.
            if self.publication.tracks_exports() {
                for (_, asset) in self.assets.installed_plans() {
                    let plan = asset.installed.verified();
                    for (&id, output) in &plan.interface.outputs {
                        let name = &output.name.current;
                        if self.publication.tracks_export(name) {
                            let reads = self.export_reads(&plan, id);
                            let latest = self.latest_write(&plan, &reads);
                            self.publication.export_revision(name, latest)?;
                        }
                    }
                }
            }
            if home {
                self.roots.homes.remove(self.roots.space);
            }
            return Ok(());
        };
        let hash = instance.plan;
        let verified = self
            .assets
            .root(hash)
            .ok_or("Unknown root")?
            .installed
            .verified();
        let plan = verified.executable();
        let mut published = None;
        let mut relations = BTreeSet::new();
        let mut revisions = BTreeMap::new();
        let mut refused = BTreeSet::new();
        for (&id, output) in &plan.interface.outputs {
            let reads = self.export_reads(plan, id);
            let latest = self.latest_write(plan, &reads);
            let name = &output.name.current;
            let revision = self.publication.export_revision(name, latest)?;
            if self
                .publication
                .exports
                .get(name)
                .is_some_and(|e| e.output.is_err())
            {
                refused.insert(name.clone());
            }
            revisions.insert(name.clone(), revision);
            relations.extend(reads);
        }
        relations.extend(
            self.installations[instance.id.as_bytes()]
                .inputs
                .values()
                .map(|f| f.relation),
        );
        demand::include_targets(plan, &mut relations);
        if relations
            .iter()
            .any(|&r| image.sequenced().relation(key(plan, r)).is_none())
        {
            world::promote(
                &self.publication.dependencies,
                image,
                store,
                plan,
                relations.clone(),
            )?;
        }
        let image = image.sequenced();
        let root = Arc::new(image.clone());
        let home = home.then_some(self.roots.space);
        let externals = snapshot_externals_from_image(store, plan, image, home)?;
        let identity = store.space_identity()?;
        let bindings = store.read(|s| s.bindings(instance.id))?;
        for &principal in &self.principals {
            if !role(principal, &self.roots.roles).is_some_and(Role::can_read) {
                continue;
            }
            let actor = ActingSession {
                id: SessionId(0),
                principal,
            };
            let policy = self.base_policy(*instance.id.as_bytes(), labels, actor, 0, None);
            let Some(policy) = self.input_policy(policy, plan, labels, actor, true)? else {
                continue;
            };
            let prior = previous
                .get(&principal.0)
                .filter(|s| s.hash == hash && s.policy.instance == policy.instance);
            let counts = class_counts(
                prior.map(Arc::as_ref),
                changed,
                image,
                &self.reader(principal, policy.instance),
                plan,
                &relations,
            )?;
            let mut seeds = vec![];
            let mut defaults = vec![];
            if let Some(directory) = &self.installations[&policy.instance].selection.directory {
                directory.bind(plan, &policy, &mut seeds)?;
            } else {
                let held = |key, id: &[u8; 32]| {
                    let source = image.relation(key).ok_or("Unloaded relation")?;
                    Ok(source.slot(id).is_some())
                };
                let bound = bound_columns(&policy.inputs, &bindings);
                defaults =
                    missing_singletons(&identity, plan, &policy, &bound, principal, labels, held)?;
                seeds.clone_from(&defaults);
            }
            let reader = self.reader(principal, policy.instance);
            let mut classes = table(labels, &policy, &seeds)?;
            for &id in counts.keys() {
                classes.insert(id, portable_class(labels, id)?);
            }
            // A bound instance is in no stored row until the first write.
            let mut externals = externals.clone();
            let bound = snapshot_externals_from_rows(store, plan, &defaults, home)?;
            if !bound.is_empty() {
                Arc::make_mut(&mut externals).extend(bound.iter());
            }
            let rows = SnapshotRows::Resident {
                root: root.clone(),
                reader: Box::new(reader),
                relations: relations.clone(),
                defaults,
                classes: counts,
            };
            let snapshot = Arc::new(Snapshot {
                space: self.roots.space,
                generation: image.positions().generation,
                role_revision: self.publication.role_revision,
                revisions: revisions.clone(),
                loaded: self.loaded,
                refused: refused.clone(),
                assets: self.assets.clone(),
                hash,
                identity: store.space_identity()?,
                classes,
                externals,
                policy,
                rows,
            });
            Arc::make_mut(&mut self.roots.local).insert(principal.0, snapshot.clone());
            if principal.0 == self.roots.space
                && role(principal, &self.roots.roles) == Some(Role::Owner)
            {
                published = Some(snapshot);
            }
        }
        if let Some(root) = published {
            self.roots
                .homes
                .snapshots
                .write()
                .expect("home snapshots")
                .insert(self.roots.space, Home::Ready(root));
        } else if home.is_some() {
            self.roots.homes.remove(self.roots.space);
        }
        Ok(())
    }
}

/// Checks local classes before Home facts participate in evaluation.
pub(crate) fn check_local_labels(
    auth: &Verified,
    direct: Option<PrincipalId>,
    reader: Option<PrincipalId>,
    labels: &LabelStore,
    time: u64,
    classes: impl Iterator<Item = u32>,
) -> HostResult<()> {
    check_local_shapes(
        auth,
        direct,
        reader,
        labels,
        time,
        classes
            .filter(|&id| id != 0)
            .map(|id| labels.class_shape(id)),
    )
}

/// The same for labels that need no class.
pub(crate) fn check_local_shapes<'a>(
    auth: &Verified,
    direct: Option<PrincipalId>,
    reader: Option<PrincipalId>,
    labels: &LabelStore,
    time: u64,
    shapes: impl Iterator<Item = Option<&'a FactoredLabel>>,
) -> HostResult<()> {
    if direct.is_none() && reader.is_none() {
        return Err("No local reader".into());
    }
    let mut shapes = shapes.peekable();
    if shapes.peek().is_none() {
        return Ok(());
    }
    let admits = local_admission(auth, direct, reader, labels.position(), time);
    for shape in shapes {
        if !admits(shape.ok_or("Missing label class")?)? {
            return Err("Read outside delegation scope".into());
        }
    }
    Ok(())
}

/// Check each route separately. A fact from the grant cannot satisfy the
/// session's own clearance, or make the grant wider than its stated bound.
fn local_admission(
    auth: &Verified,
    direct: Option<PrincipalId>,
    reader: Option<PrincipalId>,
    position: commonfabric_core_kernel::MemoPosition,
    time: u64,
) -> impl Fn(&FactoredLabel) -> HostResult<bool> + '_ {
    use commonfabric_core_kernel::{Clearance, make_principal};
    let clearance = |p| {
        Clearance::new(
            &make_principal(time, &[Atom::User(subject(p))]),
            &[],
            position,
            auth.limit_as(p).as_ref(),
        )
    };
    let direct = direct.map(clearance);
    let delegated = reader.map(clearance);
    move |shape| {
        portable_shape(shape)?;
        let own = direct.as_ref().is_some_and(|c| c.allows(shape));
        let via_person = delegated.as_ref().is_some_and(|c| c.allows(shape));
        Ok(own || via_person)
    }
}

/// A session reads for a person whose Home has a call with a label outside the
/// session's limit. Other rows keep their own labels.
#[test]
fn a_home_distinguishes_a_withheld_call_from_a_withheld_result() {
    let plan = super::tests::compile(
        r#"
import { handler, once, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { name: Default<string, "">; told: Default<number, 0> }
const tell = handler<{ by: number }, State>(({ by }, s) => { s.told += by; });
export default pattern((s: PatternState<State>) => {
  const telling = tell(s);
  const call = once(telling, s.name === "" ? undefined : { by: 1 });
  return { name: s.name, pending: call.pending, telling };
});
"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home.plan");
    std::fs::write(&path, &plan.plan_bytes).unwrap();
    let assets = Arc::new(PlanAssets::load(&[path]).unwrap());
    let hash = PlanHash(plan.plan_hash);
    let (calls, others): (Vec<_>, Vec<_>) = {
        let plan = assets.entries[&hash].installed.verified();
        let relations = plan.relations.keys().copied();
        relations.partition(|&id| calls::caller(&plan, id).is_some())
    };
    let [call] = calls[..] else {
        panic!("{calls:?}")
    };
    let row = |relation, existence, field, class| {
        let mut row = image::Row {
            id: [relation as u8; 32],
            ..Default::default()
        };
        row.labels.existence = existence;
        row.fields.insert(field, Stored::Bool(true));
        row.field_labels.insert(field, class);
        ConfirmedRow {
            relation: RelationId(relation),
            row,
        }
    };
    let plan = assets.entries[&hash].installed.verified();
    let rows = [row(call.0, 1, 11, 2), row(others[0].0, 0, 1, 3)];
    let key = RowKey {
        relation: call,
        id: Id::from_bytes([call.0 as u8; 32]),
    };
    let limited = |outside: &[u32]| unread_calls(&plan, &rows, &outside.iter().copied().collect());
    for (outside, known) in [
        (&[2][..], true),
        (&[1], false),
        (&[1, 2], false),
        (&[2, 3], true),
    ] {
        assert_eq!(limited(outside), [(key.clone(), known)].into());
    }
    assert!(limited(&[]).is_empty());
    assert!(limited(&[3]).is_empty());
}

#[test]
fn cached_projection_releases_replaced_home_and_its_query_parameter() -> HostResult<()> {
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId([9; 32]),
    };
    let mut source = fixture::fixture();
    let input = InputId(0);
    source.inputs.insert(
        input,
        InputDef {
            ty: fixture::INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source: WishSource::Home,
                name: "count".into(),
            }),
        },
    );
    let query = source.queries.get_mut(&fixture::QUERY).unwrap();
    let param = (fixture::QUERY, ParameterId(0));
    query.parameters.push(Parameter {
        id: param.1,
        ty: fixture::INT,
        source: ParameterSource::Input { input },
    });
    query.viewer_dependent = true;
    query.inputs.insert(ViewInput::Binding { input });
    source.views.get_mut(&fixture::VIEW).unwrap().inputs = query.inputs.clone();
    let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
    let snapshot = |generation| {
        Arc::new(Snapshot {
            space: [1; 32],
            generation,
            role_revision: 0,
            revisions: Default::default(),
            loaded: 0,
            refused: Default::default(),
            assets: Default::default(),
            externals: Default::default(),
            hash: plan.hash(),
            identity: SpaceIdentity::new(&[1; 32]),
            policy: Default::default(),
            classes: Default::default(),
            rows: SnapshotRows::Dynamic {
                rows: vec![],
                lock: None,
            },
        })
    };
    let roots = Roots::default();
    let home = snapshot(1);
    let old = Arc::downgrade(&home);
    roots.homes.park(actor.principal.0, home);
    let mut cache = Worlds::default();
    let image = MemoryImage::new(Default::default());
    let labels = LabelStore::default();
    let policy = BrowserPolicy::default();
    let supplied = {
        let mut projection = cache.project(
            &plan,
            actor.principal,
            &policy,
            &labels,
            image.sequenced(),
            None,
        )?;
        roots.attach(actor, &source, &mut projection.world);
        assert_eq!(old.strong_count(), 2);
        let value = Datum::new(
            commonfabric_core_exec::Value::Int(1),
            projection.dictionary.public(),
        );
        let supplied = std::rc::Rc::downgrade(&value.value);
        projection.world.query_parameters.insert(param, value);
        supplied
    };
    assert_eq!(cache.mark_projection(), Some(false));
    let offers = roots.home_offers(actor);
    assert!(!roots.offers_changed(actor, &offers));
    roots.homes.park(actor.principal.0, snapshot(2));
    assert!(roots.offers_changed(actor, &offers));
    drop(offers);
    assert!(old.upgrade().is_none());
    assert!(supplied.upgrade().is_none());
    Ok(())
}
