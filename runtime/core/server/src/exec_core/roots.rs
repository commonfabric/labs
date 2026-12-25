//! Publishes committed root images to readers of the same principal.

use super::*;
use commonfabric_core_exec::{Datum, Refusal, RowKey, VerifiedPlan, World, wish};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::instances::{ExternalInstance, Instance};

use crate::lifecycle::chain::Verified;
use std::sync::{Mutex, RwLock};

enum Home {
    Unregistered,
    Ready(Arc<Snapshot>),
    Published(HeadReader),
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
    /// The wishes for another type than the one on offer. The log names each
    /// once, because a page finds the same one at every refresh.
    pub(crate) misfits: Arc<Mutex<BTreeSet<wish::Misfit>>>,
}

/// How many misfits the server remembers. Past it, the log can repeat one.
const MISFITS: usize = 1024;

impl Homes {
    fn report_misfits(&self, world: &mut World) {
        let known = self.misfits.clone();
        world.wishes.misfit = Some(std::rc::Rc::new(move |found| {
            let mut known = known.lock().expect("reported misfits");
            if known.len() >= MISFITS {
                known.clear();
            }
            if known.insert(found) {
                diagnostics::misfit(found.plan, found.input);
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
            // exists and cannot be read now.
            Some(Home::Unregistered) | None => Offers::Nothing,
        }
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
        let mut missing = Vec::new();
        let person = auth.and_then(Verified::read_home);
        for principal in [Some(actor), person].into_iter().flatten() {
            if let Some(home) = self.get(principal.0) {
                for label in home.classes.values() {
                    if (principal == actor
                        || auth.is_some_and(|auth| auth.admits_read_label(label)))
                        && class(&labels, label.clone()).is_err()
                    {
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

    fn fallback(
        &self,
        own: Option<&Snapshot>,
        auth: &Verified,
        plan: &ExecutablePlan,
        parts: &[lookups::Lookup],
    ) -> Option<(PrincipalId, Arc<Snapshot>)> {
        let person = auth.read_home()?;
        let fallback = plan
            .inputs
            .values()
            .filter_map(|i| i.wish.as_ref())
            .chain(parts.iter().map(|lookup| &lookup.wish))
            .filter(|w| w.source == WishSource::Home)
            .any(|w| own.is_none_or(|s| !s.exports(&w.name)));
        let root = self.get(person.0)?;
        let root = fallback.then(|| root.within(|label| auth.admits_read_label(label)));
        root.flatten().map(|root| (person, root))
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
        let address = address(actor);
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
        let offers = match verified {
            Some(auth) if !auth.covers(&actor.0) => Offers::Unknown,
            _ => self.find(actor.0),
        };
        let nothing = matches!(offers, Offers::Nothing);
        let own = match offers {
            Offers::From(home) => Some(home),
            Offers::Nothing | Offers::Unknown => None,
        };
        if let Some((person, root)) =
            verified.and_then(|auth| self.fallback(own.as_deref(), auth, plan, parts))
        {
            world.wishes.designate(address, root.clone());
            return WishInputs {
                root: Some(root),
                local: None,
                empty_home: false,
                person: Some(person),
                profile: own.map(|root| (address, root)),
            };
        }
        let own = own.and_then(|root| match verified {
            Some(verified) => root.within(|label| verified.admits_label(label)),
            None => Some(root),
        });
        if let Some(root) = own {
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

#[derive(Debug)]
pub(super) struct WishRefused;

impl std::fmt::Display for WishRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unavailable published export")
    }
}

impl std::error::Error for WishRefused {}

impl WishInputs {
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
            WishSource::Space => (roots.space, roots.local.get(&actor.principal.0)),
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
        caller: &commonfabric_core_exec::cfc::Session,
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
        caller: &commonfabric_core_exec::cfc::Session,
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
                    let value = eval.as_view().looked_up(input, optional, labels);
                    values.insert(input, value);
                    if eval.optional_wish(input) && eval.withheld_wish(input, labels) {
                        withheld.push(input);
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
        for input in withheld {
            world.wishes.withhold(plan.hash(), input);
            if selected.is_none() {
                values.insert(input, Datum::new(Value::Undefined, labels.public()));
            }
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

#[derive(Clone)]
enum SnapshotRows {
    Dynamic {
        rows: Vec<ConfirmedRow>,
        lock: Option<Vec<u8>>,
    },
    Resident {
        root: Arc<image::Root>,
        reader: Reader,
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
    if let (Some(SnapshotRows::Resident { root, classes, .. }), Some(changed)) =
        (prior.map(|s| &s.rows), changed)
    {
        let mut counts = classes.clone();
        for &(k, id) in changed {
            if k.lineage != plan.header.lineage || !relations.contains(&k.relation) {
                continue;
            }
            let row = |root: &image::Root| {
                let source = root.relation(k)?;
                source
                    .unindexed_row(source.slot(&id)?)
                    .filter(|r| reader.visible(plan, k.relation, r))
            };
            if let Some(old) = row(root) {
                for id in row_classes(&old) {
                    let count = counts.get_mut(&id).ok_or("Missing class count")?;
                    *count -= 1;
                    if *count == 0 {
                        counts.remove(&id);
                    }
                }
            }
            if let Some(new) = row(image) {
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

fn resolve_external_map(
    store: &Store,
    handles: BTreeSet<Id>,
) -> HostResult<Arc<BTreeMap<Id, ExternalInstance>>> {
    if handles.is_empty() {
        return Ok(Arc::new(BTreeMap::new()));
    }
    let resolved = store.read(|s| {
        let mut out = BTreeMap::new();
        for id in handles {
            if let Some(target) = s.external_instance(id)? {
                out.insert(id, target);
            }
        }
        Ok(out)
    })?;
    Ok(Arc::new(resolved))
}

fn snapshot_externals_from_rows(
    store: &Store,
    plan: &ExecutablePlan,
    rows: &[client::ConfirmedRow],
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
    resolve_external_map(store, handles)
}

fn snapshot_externals_from_image(
    store: &Store,
    plan: &ExecutablePlan,
    image: &image::Root,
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
    resolve_external_map(store, handles)
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    generation: u64,
    role_revision: u64,
    pub(super) revisions: BTreeMap<Text, u64>,
    /// The batch at which the image was last loaded from the store.
    loaded: u64,
    pub(super) refused: BTreeSet<Text>,
    assets: Arc<PlanAssets>,
    hash: PlanHash,
    identity: Arc<SpaceIdentity>,
    policy: BrowserPolicy,
    classes: BTreeMap<u32, Label>,
    externals: Arc<BTreeMap<Id, ExternalInstance>>,
    rows: SnapshotRows,
    /// The states of calls that the session may not read. The value says whether
    /// it may know of the state, and only the result is outside its limit.
    unread: BTreeMap<RowKey, bool>,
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

impl Snapshot {
    /// The root as a session reads it that may read only what `allows` admits,
    /// or nothing if a row is outside that. The state of a call outside it is
    /// left out instead.
    fn within(self: Arc<Self>, allows: impl Fn(&Label) -> bool) -> Option<Arc<Self>> {
        if let SnapshotRows::Resident { reader, .. } = &self.rows
            && let Some(directory) = &reader.selection.directory
            && !directory
                .reference_labels(reader.principal)
                .iter()
                .all(|shape| {
                    let label = shape.as_ref().and_then(|s| portable_shape(s).ok());
                    label.is_some_and(|l| allows(&l))
                })
        {
            return None;
        }
        let outside = self.outside(&allows);
        if outside.is_empty() {
            return Some(self);
        }
        let rows = self.rows(&self.policy).ok()?;
        let plan = wish::Root::plan(&*self);
        let mut others: BTreeSet<_> = self.policy.bindings.values().copied().collect();
        let mut of_states = BTreeSet::new();
        for ConfirmedRow { relation, row } in &rows {
            if calls::caller(&plan, *relation).is_some() {
                let class = calls::classes(row);
                of_states.extend([class.existence, class.output]);
            } else {
                others.extend(row_classes(row));
            }
        }
        let of_states_only = |id| of_states.contains(id) && !others.contains(id);
        (outside.iter().all(of_states_only)).then(|| self.without_states(rows, &outside))
    }

    /// The root without the states of calls that `allows` does not admit. Its
    /// other rows stay as they are.
    fn without_calls(self: Arc<Self>, allows: impl Fn(&Label) -> bool) -> HostResult<Arc<Self>> {
        let plan = wish::Root::plan(&*self);
        let outside = match calls::any(&plan) {
            true => self.outside(&allows),
            false => Default::default(),
        };
        if outside.is_empty() {
            return Ok(self);
        }
        let states = |relation: &RelationId| calls::caller(&plan, *relation).is_some();
        let rows = match &self.rows {
            SnapshotRows::Dynamic { rows, .. } => rows.clone(),
            SnapshotRows::Resident {
                root,
                reader,
                relations,
                ..
            } => {
                let relations = relations.iter().copied().filter(states);
                world::rows(root, &plan, reader.clone(), relations)?
            }
        };
        Ok(self.without_states(rows, &outside))
    }

    /// The label classes that `allows` does not admit.
    fn outside(&self, allows: &impl Fn(&Label) -> bool) -> BTreeSet<u32> {
        let outside = self.classes.iter().filter(|(_, label)| !allows(label));
        outside.map(|(&id, _)| id).collect()
    }

    /// Leaves out the states of calls among `rows` that need a class of `outside`.
    fn without_states(&self, rows: Vec<ConfirmedRow>, outside: &BTreeSet<u32>) -> Arc<Self> {
        let plan = wish::Root::plan(self);
        let states = (rows.into_iter())
            .filter(|row| calls::caller(&plan, row.relation).is_some())
            .map(|ConfirmedRow { relation, row }| {
                let id = Id::from_bytes(row.id);
                (RowKey { relation, id }, calls::classes(&row))
            });
        let states = BTreeMap::from_iter(states);
        let mut root = self.clone();
        root.unread = calls::unread(states.iter(), outside);
        Arc::new(root)
    }

    /// The rows of the root, with the defaults of singletons that have none and
    /// the values that its inputs are bound to.
    fn rows(&self, policy: &BrowserPolicy) -> HostResult<Vec<ConfirmedRow>> {
        match &self.rows {
            SnapshotRows::Dynamic { rows, .. } => Ok(rows.clone()),
            SnapshotRows::Resident {
                root,
                reader,
                relations,
                defaults,
                ..
            } => {
                let plan = wish::Root::plan(self);
                let relations = relations.iter().copied();
                let mut rows = world::rows(root, &plan, reader.clone(), relations)?;
                rows.extend(defaults.iter().cloned());
                if let Some(directory) = &reader.selection.directory {
                    directory.bind(&plan, policy, &mut rows)?;
                }
                Ok(rows)
            }
        }
    }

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
        let lock = core.lineage_lock(root.lineage)?;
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
        let classes = table(&labels, &policy, &rows)?;
        let externals = snapshot_externals_from_rows(store, plan, &rows)?;
        let snapshot = Snapshot {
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
            identity: store.space_identity()?.into(),
            classes,
            externals,
            policy,
            rows: SnapshotRows::Dynamic { rows, lock },
            unread: Default::default(),
        };
        Ok(Some(Arc::new(snapshot)))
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
            generation: image.positions().generation,
            role_revision: self.role_revision,
            revisions,
            loaded: self.loaded,
            refused: self.refused.clone(),
            assets: self.assets.clone(),
            hash: self.hash,
            identity: store.space_identity()?.into(),
            classes: table(labels, &policy, &rows)?,
            externals: snapshot_externals_from_rows(store, plan, &rows)?,
            policy,
            rows: SnapshotRows::Dynamic {
                rows,
                lock: lock.clone(),
            },
            unread: Default::default(),
        }))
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
        ProviderExpiry::views(plan, export.map(|(id, _)| id), now)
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
    fn materialize(&self, time: u64, labels: &mut LabelDictionary) -> Result<World, Refusal> {
        let mut classes = BTreeMap::from([(0, labels.public())]);
        for (&id, label) in &self.classes {
            classes.insert(
                id,
                labels.intern(label.clone()).map_err(|_| Refusal::Refused)?,
            );
        }
        let mut policy = self.policy.clone();
        policy.time = time;
        let rows = self.rows(&policy).map_err(|_| Refusal::Refused)?;
        let mut world = client::materialize(&policy, &self.plan(), rows, labels, &classes)?;
        if let SnapshotRows::Resident { reader, .. } = &self.rows
            && let Some(directory) = &reader.selection.directory
        {
            directory
                .apply_references(&self.plan(), reader.principal, &mut world, labels)
                .map_err(|_| Refusal::Refused)?;
        }
        world.unread_states = self.unread.clone().into();
        Ok(world)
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
        role(person, &self.roles)?.can_read().then_some(person)
    }

    /// The person whom a policy names as the current one: the actor, or the person
    /// that the session reads for if the actor may not read here.
    pub(super) fn current_person(&self, actor: ActingSession) -> PrincipalId {
        if role(actor.principal, &self.roles).is_some_and(Role::can_read) {
            return actor.principal;
        }
        self.reader(actor).unwrap_or(actor.principal)
    }

    pub(super) fn can_read(&self, actor: ActingSession) -> bool {
        self.sessions
            .get(&actor.id)
            .is_none_or(|auth| auth.live(crate::lifecycle::now()).is_ok())
            && (role(actor.principal, &self.roles).is_some_and(Role::can_read)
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
            let fact = Atom::User(subject(person));
            policy.access.facts.push(fact.clone());
            policy.access.display.push(fact);
        }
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
            (auth.covers(&self.space)
                && auth.cap().can_read()
                && role(actor.principal, &self.roles).is_some_and(Role::can_read))
            .then_some(actor.principal),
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

    /// Attaches the roots that a part reads. Parameters that the page has bound
    /// stay as they are.
    fn designate(
        &self,
        actor: ActingSession,
        plan: &ExecutablePlan,
        world: &mut World,
    ) -> WishInputs {
        world.wishes.reset(self.space);
        let local = self.local(actor);
        if let Some(root) = &local {
            world.wishes.designate(self.space, root.clone());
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

    /// The root of the space as the session reads it. A session that may read
    /// less than its person does not get the states of calls outside its limit.
    fn local(&self, actor: ActingSession) -> Option<Arc<Snapshot>> {
        let root = self.local.get(&actor.principal.0)?.clone();
        let Some(auth) = (self.sessions.get(&actor.id)).filter(|v| v.has_read_grant()) else {
            return Some(root);
        };
        let direct = auth.covers(&self.space)
            && auth.cap().can_read()
            && role(actor.principal, &self.roles).is_some_and(Role::can_read);
        let allows =
            |label: &Label| direct && auth.admits_label(label) || auth.admits_read_label(label);
        root.without_calls(allows).ok()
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

    fn export_reads(&self, plan: &ExecutablePlan, id: ViewId) -> BTreeSet<RelationId> {
        let inputs = &plan.views[&id].inputs;
        let mut reads = demand::collections(plan, inputs.iter().cloned());
        reads.extend(calls::read_by(plan, id));
        for dependency in demand::dependencies(plan, inputs.iter().cloned()) {
            if let ViewInput::Binding { input } = dependency {
                reads.extend(
                    self.installations
                        .values()
                        .filter(|s| s.lineage == plan.header.lineage)
                        .filter_map(|s| s.inputs.get(&input).map(|f| f.relation)),
                );
            }
        }
        demand::include_targets(plan, &mut reads);
        reads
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
    fn published_root(&self, store: &Store) -> HostResult<Option<Instance>> {
        let root = store.read(|s| s.root_instance())?;
        Ok(root.filter(|root| !self.assets.refused.contains_key(&root.plan)))
    }

    /// Loads a producer's export inputs when its first artifact arrives.
    pub(super) fn prepare_exports(&self, store: &Store, image: &mut MemoryImage) -> HostResult<()> {
        let Some(root) = self.published_root(store)? else {
            return Ok(());
        };
        let plan = self
            .assets
            .root(root.plan)
            .ok_or("Unknown root")?
            .installed
            .verified();
        self.promote_exports(store, image, &plan, *root.id.as_bytes())
    }

    pub(super) fn promote_exports(
        &self,
        store: &Store,
        image: &mut MemoryImage,
        plan: &ExecutablePlan,
        instance: [u8; 32],
    ) -> HostResult<()> {
        let mut relations = plan
            .interface
            .outputs
            .keys()
            .flat_map(|&id| self.export_reads(plan, id))
            .collect::<BTreeSet<_>>();
        relations.extend(
            self.installations
                .get(&instance)
                .ok_or("Missing export provider")?
                .inputs
                .values()
                .map(|f| f.relation),
        );
        world::promote(
            &self.publication.dependencies,
            image,
            store,
            plan,
            relations,
        )
    }

    pub(super) fn publish_roots(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        image: &image::Root,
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
        let root = Arc::new(image.clone());
        let externals = snapshot_externals_from_image(store, plan, image)?;
        let identity = store.space_identity()?;
        let bindings = store.read(|s| s.bindings(instance.id))?;
        for &principal in &self.principals {
            if !role(principal, &self.roots.roles).is_some_and(Role::can_read) {
                continue;
            }
            let Some(policy) = self.reader_policy(
                *instance.id.as_bytes(),
                plan,
                labels,
                ActingSession {
                    id: SessionId(0),
                    principal,
                },
                0,
            )?
            else {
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
            let bound = snapshot_externals_from_rows(store, plan, &defaults)?;
            if !bound.is_empty() {
                Arc::make_mut(&mut externals).extend(bound.iter());
            }
            let rows = SnapshotRows::Resident {
                root: root.clone(),
                reader,
                relations: relations.clone(),
                defaults,
                classes: counts,
            };
            let snapshot = Arc::new(Snapshot {
                generation: image.positions().generation,
                role_revision: self.publication.role_revision,
                revisions: revisions.clone(),
                loaded: self.loaded,
                refused: refused.clone(),
                assets: self.assets.clone(),
                hash,
                identity: store.space_identity()?.into(),
                classes,
                externals,
                policy,
                rows,
                unread: Default::default(),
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
        } else if home {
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

fn check_local_shapes<'a>(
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
    let direct = direct.map(|p| crate::describe::clearance_at(p, labels, time));
    let delegated = reader.map(|p| crate::describe::clearance_at(p, labels, time));
    for shape in shapes {
        let shape = shape.ok_or("Missing label class")?;
        let label = portable_shape(shape)?;
        let own = direct.as_ref().is_some_and(|c| c.allows(shape)) && auth.admits_label(&label);
        let via_person =
            delegated.as_ref().is_some_and(|c| c.allows(shape)) && auth.admits_read_label(&label);
        if !own && !via_person {
            return Err("Read outside delegation scope".into());
        }
    }
    Ok(())
}

/// A session reads for a person whose Home has a call with a label outside the
/// session's limit. Only that call is left out, unless a row needs the label.
#[test]
fn a_session_with_a_limit_keeps_a_home_whose_call_it_may_not_read() {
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
    let private = |id| Label {
        confidentiality: vec![vec![Atom::User(format!("person {id}"))]],
        ..Default::default()
    };
    // Classes 1 and 2 are of the state, and class 3 is of the other row.
    let home = |bindings: PlanTable<PolicyId, u32>| {
        Arc::new(Snapshot {
            generation: 1,
            role_revision: 0,
            revisions: Default::default(),
            loaded: 0,
            refused: Default::default(),
            assets: assets.clone(),
            externals: Default::default(),
            hash,
            identity: SpaceIdentity::new(&[1; 32]).into(),
            policy: BrowserPolicy {
                bindings,
                ..Default::default()
            },
            classes: [1, 2, 3].map(|id| (id, private(id))).into(),
            rows: SnapshotRows::Dynamic {
                rows: vec![row(call.0, 1, 11, 2), row(others[0].0, 0, 1, 3)],
                lock: None,
            },
            unread: Default::default(),
        })
    };
    let limited = |root: &Arc<Snapshot>, outside: &[u32]| {
        let refused: Vec<_> = outside.iter().map(|&id| private(id)).collect();
        root.clone().within(|label| !refused.contains(label))
    };
    let root = home(Default::default());
    assert!(Arc::ptr_eq(&limited(&root, &[]).unwrap(), &root));
    let key = RowKey {
        relation: call,
        id: Id::from_bytes([call.0 as u8; 32]),
    };
    for (outside, known) in [(&[2][..], true), (&[1], false), (&[1, 2], false)] {
        let narrowed = limited(&root, outside).unwrap();
        assert_eq!(narrowed.unread, [(key.clone(), known)].into());
        assert!(root.unread.is_empty());
    }
    assert!(limited(&root, &[3]).is_none());
    assert!(limited(&root, &[2, 3]).is_none());
    // A policy of the Home needs the label too.
    assert!(limited(&home([(PolicyId(0), 2)].into()), &[2]).is_none());
    // The root of the space keeps its other rows.
    let narrowed = (root.clone()).without_calls(|label| ![private(2), private(3)].contains(label));
    assert_eq!(narrowed.unwrap().unread, [(key, true)].into());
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
            generation,
            role_revision: 0,
            revisions: Default::default(),
            loaded: 0,
            refused: Default::default(),
            assets: Default::default(),
            externals: Default::default(),
            hash: plan.hash(),
            identity: SpaceIdentity::new(&[1; 32]).into(),
            policy: Default::default(),
            classes: Default::default(),
            rows: SnapshotRows::Dynamic {
                rows: vec![],
                lock: None,
            },
            unread: Default::default(),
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
    roots.homes.park(actor.principal.0, snapshot(2));
    assert!(old.upgrade().is_none());
    assert!(supplied.upgrade().is_none());
    Ok(())
}
