//! Keeps verified plans in memory for the spaces that run them.
//!
//! A space decodes and verifies a plan before its first use of it. It then
//! runs the same copy for as long as the server keeps it. Each space has its
//! own copies. One limit for the whole server applies to the copies that
//! nothing uses at the moment.

use crate::{
    HostResult,
    directory::application::owner_readers,
    exec_core::{cursor, lookups::Parts},
    http::PlanAssets,
};
use axum::body::Bytes;
use commonfabric_core_compiler::recorded_version;
use commonfabric_core_exec::{
    eval::indexed::SortedWindow,
    space_instance::{PrivatePlan, following::installed_source, outdated},
};
use commonfabric_core_ir::plan::{
    ExecutablePlan, PlanHash, QueryId, SubPlanTarget, WishSource, WishSpec, decode_executable,
    executable_hash,
};
use commonfabric_core_store::{binding::Store, instances::Instance};
use commonfabric_core_verify::{InstalledPlan, PlanRejection, VerifiedPlan};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

/// The memory that one server uses for plans that no session or request
/// holds at the moment.
const IDLE_BYTES: usize = 256 * 1024 * 1024;

/// Estimates the memory of a verified plan from the size of its stored form.
/// A small plan has a larger share of fixed parts.
const fn estimate(stored: usize) -> usize {
    24 * 1024 + 16 * stored
}

/// A verified plan with the bytes it was decoded from.
pub(crate) struct PlanAsset {
    pub(crate) bytes: Bytes,
    pub(crate) installed: Arc<InstalledPlan>,
    /// What the parts of the plan need from the host that composes them.
    pub(crate) parts: Parts,
    windows: BTreeMap<QueryId, SortedWindow>,
    addresses_only: OnceLock<bool>,
    used: AtomicU64,
    /// The imports of a plan that a branch installed. The store may lack the
    /// plan and them.
    private: OnceLock<BTreeMap<PlanHash, Arc<Self>>>,
}

impl PlanAsset {
    pub(crate) fn new(bytes: Bytes, installed: InstalledPlan, parts: Parts) -> Self {
        Self {
            bytes,
            parts,
            windows: cursor::projected_windows(installed.verified().executable()),
            installed: Arc::new(installed),
            addresses_only: OnceLock::new(),
            used: Default::default(),
            private: Default::default(),
        }
    }

    pub(crate) fn verified(&self) -> VerifiedPlan<'_> {
        self.installed.verified()
    }

    /// The wishes of the plan, of its parts, and of the instances that their
    /// handlers make.
    pub(crate) fn wishes(&self) -> impl Iterator<Item = &WishSpec> {
        let own = self.inputs.values().filter_map(|input| input.wish.as_ref());
        let others = self.parts.lookups.iter().chain(&self.parts.made);
        own.chain(others.map(|lookup| &lookup.wish))
    }

    /// Whether the plan or a part of it looks up something in the viewer's home.
    pub(crate) fn reads_home(&self) -> bool {
        self.wishes().any(|wish| wish.source == WishSource::Home)
    }

    /// Whether a page that opens its own instances can use their addresses alone.
    pub(crate) fn addresses_only(&self) -> bool {
        *self
            .addresses_only
            .get_or_init(|| crate::exec_core::window::addresses_only(self))
    }

    /// The exports of the plan about which this server gives evidence to a
    /// rule that requires `TransformedBy`.
    pub(crate) fn endorsed(&self) -> Vec<String> {
        let plan = self.verified();
        let approved = plan.executable().interface.transformations.iter();
        approved
            .filter(|(id, _)| plan.endorsed_operation(**id).is_some())
            .map(|(_, op)| String::from_utf8_lossy(op.symbol.index_key()).into_owned())
            .collect()
    }

    /// The windows that the engine can read through an index.
    pub(crate) fn windows(&self) -> &BTreeMap<QueryId, SortedWindow> {
        &self.windows
    }

    fn cost(&self) -> usize {
        let private = self.private.get().into_iter().flatten();
        let private: usize = private.map(|(_, plan)| estimate(plan.bytes.len())).sum();
        estimate(self.bytes.len()) + private
    }
}

impl Deref for PlanAsset {
    type Target = ExecutablePlan;

    fn deref(&self) -> &ExecutablePlan {
        self.verified().executable()
    }
}

/// A plan that is read for its declarations and not run.
pub(crate) enum Declared {
    Verified(Arc<PlanAsset>),
    Decoded(Box<ExecutablePlan>),
}

impl Declared {
    pub(crate) fn into_owned(self) -> ExecutablePlan {
        match self {
            Self::Verified(plan) => (**plan).clone(),
            Self::Decoded(plan) => *plan,
        }
    }
}

impl Deref for Declared {
    type Target = ExecutablePlan;

    fn deref(&self) -> &ExecutablePlan {
        match self {
            Self::Verified(plan) => plan,
            Self::Decoded(plan) => plan,
        }
    }
}

/// The verified plans of all open spaces of a server.
///
/// A plan that a session or a request holds stays, and removing it would free
/// nothing. The limit applies to the others, and the plan that was used least
/// recently goes first.
pub(crate) struct VerifiedPlans {
    limit: usize,
    clock: AtomicU64,
    spaces: AtomicU64,
    plans: Mutex<Copies>,
}

/// The copies of each space, by the number that the space got when it opened.
type Copies = BTreeMap<(u64, PlanHash), Arc<PlanAsset>>;

impl Default for VerifiedPlans {
    fn default() -> Self {
        Self::with_limit(IDLE_BYTES)
    }
}

impl VerifiedPlans {
    fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            clock: Default::default(),
            spaces: Default::default(),
            plans: Default::default(),
        }
    }

    fn touch(&self, plan: &PlanAsset) {
        let now = self.clock.fetch_add(1, Ordering::Relaxed);
        plan.used.store(now, Ordering::Relaxed);
    }

    fn keep(&self, space: u64, hash: PlanHash, plan: Arc<PlanAsset>) {
        self.touch(&plan);
        let mut plans = self.plans.lock().expect("verified plans");
        let replaced = plans.insert((space, hash), plan);
        let removed = self.trim(&mut plans);
        // Freeing a large plan takes time that other spaces need not wait for.
        drop(plans);
        drop((replaced, removed));
    }

    fn forget(&self, space: u64, hash: PlanHash) {
        let removed = self
            .plans
            .lock()
            .expect("verified plans")
            .remove(&(space, hash));
        drop(removed);
    }

    /// Applies the limit to plans whose sessions have ended, and removes the
    /// plans of spaces that have closed.
    pub(crate) fn sweep(&self) {
        let mut plans = self.plans.lock().expect("verified plans");
        let mut removed: Vec<_> = plans
            .extract_if(.., |_, plan| {
                Arc::strong_count(plan) == 1 && Arc::weak_count(plan) == 0
            })
            .map(|(_, plan)| plan)
            .collect();
        removed.extend(self.trim(&mut plans));
        drop(plans);
    }

    fn trim(&self, plans: &mut Copies) -> Vec<Arc<PlanAsset>> {
        let mut idle: Vec<_> = plans
            .iter()
            .filter(|(_, plan)| Arc::strong_count(plan) == 1)
            .map(|(&key, plan)| (plan.used.load(Ordering::Relaxed), key, plan.cost()))
            .collect();
        let mut held: usize = idle.iter().map(|(_, _, cost)| cost).sum();
        idle.sort_unstable();
        idle.into_iter()
            .map_while(|(_, key, cost)| {
                (held > self.limit).then(|| {
                    held -= cost;
                    plans.remove(&key)
                })
            })
            .flatten()
            .collect()
    }
}

/// The durable position and the local transactions of the connection
/// that read it. SQLite's data version only covers other connections.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Position {
    generation: u64,
    batch: u64,
    data: i64,
    connection: u64,
    epoch: u64,
}

/// What the store says about roots and their imports at one position.
#[derive(Default)]
struct Roots {
    position: Option<Position>,
    providers: Option<BTreeSet<PlanHash>>,
    /// The plans whose stored bytes were compared with the verified ones.
    current: BTreeSet<PlanHash>,
    imports: BTreeMap<PlanHash, Imports>,
}

/// The parts of a [`PlanAssets`], without a hold on its plans.
struct Imports {
    entries: Vec<(PlanHash, Weak<PlanAsset>)>,
    order: Vec<PlanHash>,
    libraries: BTreeSet<PlanHash>,
    registered: BTreeSet<PlanHash>,
}

/// The verified plans that one space has used.
#[derive(Default)]
pub(crate) struct SpacePlans {
    server: Arc<VerifiedPlans>,
    space: u64,
    used: RefCell<BTreeMap<PlanHash, Weak<PlanAsset>>>,
    /// Plans that this build cannot run. The hash of a plan fixes that,
    /// because it covers the hashes of the imports.
    refused: RefCell<BTreeMap<PlanHash, PlanRejection>>,
    /// Running plans that lack a fix for installed patterns.
    pub(crate) unfixed: BTreeSet<PlanHash>,
    /// Only a refused or outdated import also requires replacing its parent.
    used_unfixed: RefCell<BTreeSet<PlanHash>>,
    /// Refused and outdated plans that the server has not looked at yet.
    unreplaced: RefCell<BTreeSet<PlanHash>>,
    roots: RefCell<Roots>,
    /// Rules that were looked up in earlier versions of a list's owner.
    owners: RefCell<BTreeMap<owner_readers::Key, Arc<owner_readers::Rules>>>,
}

impl SpacePlans {
    pub(crate) fn new(server: Arc<VerifiedPlans>) -> Self {
        Self {
            space: server.spaces.fetch_add(1, Ordering::Relaxed),
            server,
            ..Default::default()
        }
    }

    /// The same plans for a read on a copy of the space. The copy looks up the
    /// roots and their imports itself, because their position belongs to one
    /// connection.
    pub(crate) fn reading_copy(&self) -> Self {
        Self {
            server: self.server.clone(),
            space: self.space,
            used: self.used.clone(),
            refused: self.refused.clone(),
            unfixed: self.unfixed.clone(),
            used_unfixed: self.used_unfixed.clone(),
            unreplaced: self.unreplaced.clone(),
            owners: Default::default(),
            roots: Default::default(),
        }
    }

    fn held(&self, hash: PlanHash) -> Option<Arc<PlanAsset>> {
        let plan = self.used.borrow().get(&hash)?.upgrade()?;
        self.server.touch(&plan);
        Some(plan)
    }

    /// Returns a plan that this space has verified, if `bytes` still hold it.
    pub(crate) fn verified(&self, hash: PlanHash, bytes: &[u8]) -> Option<Arc<PlanAsset>> {
        self.held(hash).filter(|plan| plan.bytes == bytes)
    }

    /// Returns a verified plan whose stored bytes `current` already covers.
    pub(crate) fn current(
        &self,
        hash: PlanHash,
        current: &BTreeSet<PlanHash>,
    ) -> Option<Arc<PlanAsset>> {
        current.contains(&hash).then(|| self.held(hash)).flatten()
    }

    pub(crate) fn keep(&self, hash: PlanHash, plan: PlanAsset) -> Arc<PlanAsset> {
        if outdated(&plan) {
            self.unreplaced.borrow_mut().insert(hash);
        } else if self.unfixed.contains(&hash) {
            self.used_unfixed.borrow_mut().insert(hash);
        }
        let plan = Arc::new(plan);
        self.server.keep(self.space, hash, plan.clone());
        let mut used = self.used.borrow_mut();
        used.retain(|_, plan| plan.strong_count() > 0);
        used.insert(hash, Arc::downgrade(&plan));
        plan
    }

    /// Verifies `hash` again at its next use, because its source record has
    /// changed. A session that holds the plan keeps the copy it has.
    pub(crate) fn forget(&self, hash: PlanHash) {
        self.used.borrow_mut().remove(&hash);
        self.server.forget(self.space, hash);
        self.forget_roots();
    }

    /// Returns the rules for `key`, and finds them the first time.
    pub(crate) fn owner_rules<E>(
        &self,
        key: owner_readers::Key,
        find: impl FnOnce() -> Result<owner_readers::Rules, E>,
    ) -> Result<Arc<owner_readers::Rules>, E> {
        if let Some(rules) = self.owners.borrow().get(&key) {
            return Ok(rules.clone());
        }
        let rules = Arc::new(find()?);
        self.owners.borrow_mut().insert(key, rules.clone());
        Ok(rules)
    }

    /// Returns why this build cannot run a plan that the space has tried.
    pub(crate) fn refusal(&self, hash: PlanHash) -> Option<PlanRejection> {
        self.refused.borrow().get(&hash).copied()
    }

    pub(crate) fn refuse(&self, hash: PlanHash, reason: PlanRejection) {
        self.refuse_for(hash, reason, reason);
    }

    /// Refuses a plan because it links `import`, which is refused.
    pub(crate) fn refuse_importer(&self, hash: PlanHash, import: PlanHash, reason: PlanRejection) {
        let cause = format!("links plan {}: {reason}", crate::auth::hex(&import.0));
        self.refuse_for(hash, reason, cause);
    }

    /// Names the plan and the check in the server's log, once for each space.
    fn refuse_for(&self, hash: PlanHash, reason: PlanRejection, cause: impl std::fmt::Display) {
        if self.refused.borrow_mut().insert(hash, reason).is_none() {
            self.unreplaced.borrow_mut().insert(hash);
            let plan = format!("Plan {} refused", crate::auth::hex(&hash.0));
            crate::auth::log_error(&plan, cause);
        }
    }

    pub(crate) fn has_unreplaced(&self) -> bool {
        !self.unreplaced.borrow().is_empty() || !self.used_unfixed.borrow().is_empty()
    }

    /// Returns the plans used since the last call that lack a listed fix.
    pub(crate) fn take_unfixed(&self) -> BTreeSet<PlanHash> {
        self.used_unfixed.take()
    }

    /// Returns the plans refused or found outdated since the last call.
    pub(crate) fn take_unreplaced(&self) -> BTreeSet<PlanHash> {
        self.unreplaced.take()
    }

    /// Whether the plan `root` is in `plans` or links a plan that is.
    pub(crate) fn reaches(&self, root: PlanHash, plans: &BTreeSet<PlanHash>) -> bool {
        let mut pending = vec![root];
        let mut seen = BTreeSet::new();
        while let Some(hash) = pending.pop() {
            if plans.contains(&hash) {
                return true;
            }
            if seen.insert(hash)
                && let Some(plan) = self.held(hash)
            {
                for part in plan.sub_plans.values() {
                    if let SubPlanTarget::Plan { hash } = part.target {
                        pending.push(hash);
                    }
                }
            }
        }
        false
    }

    /// Verifies the plan in `bytes` if it links no other one. A plan that does
    /// is only decoded, and its hash is not checked. Nor is that of a plan
    /// with approved functions where there is no `store` to read its source
    /// record from.
    fn single(
        &self,
        store: Option<&Store>,
        hash: PlanHash,
        bytes: &[u8],
    ) -> HostResult<Option<Declared>> {
        if let Some(plan) = self.verified(hash, bytes) {
            return Ok(Some(Declared::Verified(plan)));
        }
        if self.refusal(hash).is_some() {
            return Ok(None);
        }
        let plan = match decode_executable(bytes) {
            Ok(plan) => plan,
            Err(reason) => {
                if intact(hash, bytes) {
                    self.refuse(hash, reason.into());
                }
                return Ok(None);
            }
        };
        let approves = !plan.interface.transformations.is_empty();
        if !plan.sub_plans.is_empty() || (approves && store.is_none()) {
            return Ok(Some(Declared::Decoded(plan.into())));
        }
        match InstalledPlan::from_executable(plan, hash) {
            Ok(mut installed) => {
                if let Some(store) = store {
                    vouch(store, &mut installed)?;
                }
                let plan = PlanAsset::new(bytes.to_vec().into(), installed, Parts::default());
                Ok(Some(Declared::Verified(self.keep(hash, plan))))
            }
            Err(PlanRejection::HashMismatch) => Ok(None),
            Err(reason) => {
                self.refuse(hash, reason);
                Ok(None)
            }
        }
    }

    /// Verifies the plan in `bytes` against its hash. A plan that links others
    /// needs their code from `store`. Returns nothing for other code than the
    /// hash names, and for a plan that does not pass the checks. A read that
    /// fails is an error, because a later one can succeed.
    pub(crate) fn plan(
        &self,
        store: &Store,
        hash: PlanHash,
        bytes: &[u8],
    ) -> HostResult<Option<Arc<PlanAsset>>> {
        self.checked(store, hash, bytes, None)
    }

    /// Does the same for a plan that a branch installed. The store may lack it
    /// and its imports.
    pub(crate) fn private(
        &self,
        store: &Store,
        hash: PlanHash,
        plan: PrivatePlan<'_>,
    ) -> HostResult<Option<Arc<PlanAsset>>> {
        self.checked(store, hash, plan.root, Some(plan))
    }

    fn checked(
        &self,
        store: &Store,
        hash: PlanHash,
        bytes: &[u8],
        private: Option<PrivatePlan<'_>>,
    ) -> HostResult<Option<Arc<PlanAsset>>> {
        match self.single(Some(store), hash, bytes)? {
            Some(Declared::Verified(plan)) => return Ok(Some(plan)),
            Some(Declared::Decoded(_)) => {}
            None => return Ok(None),
        }
        let retained = private.map_or_else(Vec::new, |plan| {
            let imports = plan.imports.iter().map(|import| import.value.clone());
            imports.chain([plan.root.to_vec()]).collect()
        });
        let providers = BTreeSet::new();
        match PlanAssets::linked(store, hash, providers, self, &mut BTreeSet::new(), retained) {
            Ok(mut assets) => {
                let plan = assets.entries.remove(&hash);
                let plan = plan.filter(|plan| plan.bytes == bytes);
                if let (Some(plan), Some(_)) = (&plan, private) {
                    let _ = plan.private.set(assets.entries);
                }
                Ok(plan)
            }
            Err(_) if self.refusal(hash).is_some() => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Returns a plan that a branch installed, with its imports.
    pub(crate) fn on_branch(&self, hash: PlanHash) -> BTreeMap<PlanHash, Arc<PlanAsset>> {
        let mut plans = BTreeMap::new();
        if let Some(plan) = self.held(hash)
            && let Some(imports) = plan.private.get()
        {
            plans.clone_from(imports);
            plans.insert(hash, plan);
        }
        plans
    }

    /// Reads a plan for its declarations. A plan that does not pass the checks
    /// of this server, such as an old version, still has them.
    pub(crate) fn declared(&self, store: &Store, hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
        if let Ok(Some(plan)) = self.plan(store, hash, bytes) {
            return Some(Declared::Verified(plan));
        }
        declared(hash, bytes)
    }

    /// Does the same inside a snapshot, where the imports of a plan cannot be
    /// read. A plan that links others is verified before it runs.
    pub(crate) fn declared_in_snapshot(&self, hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
        match self.single(None, hash, bytes) {
            Ok(Some(Declared::Verified(plan))) => Some(Declared::Verified(plan)),
            _ => declared(hash, bytes),
        }
    }

    /// Returns a root with its imports and the configured providers.
    pub(crate) fn imports(&self, store: &Store, root: PlanHash) -> HostResult<Arc<PlanAssets>> {
        let (generation, batch, data) = store.plan_cache_position()?;
        let (connection, epoch) = store.plan_cache_epoch();
        let position = Position {
            generation,
            batch,
            data,
            connection,
            epoch,
        };
        let mut roots = self.roots.borrow_mut();
        if roots.position != Some(position) {
            *roots = Roots {
                position: Some(position),
                ..Default::default()
            };
        }
        self.resolve(store, root, &mut roots)
    }

    fn resolve(
        &self,
        store: &Store,
        root: PlanHash,
        roots: &mut Roots,
    ) -> HostResult<Arc<PlanAssets>> {
        if let Some(assets) = roots.imports.get(&root).and_then(|i| self.assemble(i)) {
            return Ok(Arc::new(assets));
        }
        if roots.providers.is_none() {
            let configured = configured(store)?;
            roots.providers = Some(configured.into_iter().map(|row| row.plan).collect());
        }
        let mut registered = roots.providers.clone().unwrap_or_default();
        registered.remove(&root);
        let current = &mut roots.current;
        let assets = PlanAssets::linked(store, root, registered, self, current, vec![])?;
        roots.imports.insert(
            root,
            Imports {
                entries: assets
                    .entries
                    .iter()
                    .map(|(&hash, plan)| (hash, Arc::downgrade(plan)))
                    .collect(),
                order: assets.order.clone(),
                libraries: assets.libraries.clone(),
                registered: assets.registered.clone(),
            },
        );
        Ok(Arc::new(assets))
    }

    fn assemble(&self, imports: &Imports) -> Option<PlanAssets> {
        let entries = imports.entries.iter().map(|(hash, plan)| {
            let plan = plan.upgrade()?;
            self.server.touch(&plan);
            Some((*hash, plan))
        });
        Some(PlanAssets {
            entries: entries.collect::<Option<_>>()?,
            order: imports.order.clone(),
            libraries: imports.libraries.clone(),
            registered: imports.registered.clone(),
            ..Default::default()
        })
    }

    /// Moves what is known of the store past a batch that leaves the
    /// installations as they are.
    pub(crate) fn advance(&self, store: &Store, generation: u64, batch: u64) {
        let (connection, epoch) = store.plan_cache_epoch();
        if let Some(last) = &mut self.roots.borrow_mut().position
            && last.connection == connection
            && last.generation == generation
            && last.batch.checked_add(1) == Some(batch)
            && last.epoch.checked_add(2) == Some(epoch)
        {
            last.batch = batch;
            last.epoch = epoch;
        }
    }

    /// Reads the installations again before the next use of a root.
    pub(crate) fn forget_roots(&self) {
        self.roots.take();
    }
}

/// Reads the configured instance of each lineage that the store retains a
/// plan of.
pub(crate) fn configured(store: &Store) -> HostResult<Vec<Instance>> {
    let installed = store.installed_lineages()?;
    if installed.is_empty() {
        return Ok(vec![]);
    }
    let retained = store.retained_lineages()?.into_iter();
    let retained: BTreeSet<_> = retained.map(|(_, lineage)| lineage).collect();
    installed
        .into_iter()
        .filter(|lineage| retained.contains(lineage))
        .filter_map(|lineage| crate::exec_core::install::configured(store, lineage).transpose())
        .collect()
}

/// Endorses the approved functions of `plan` if this server compiled it. The
/// source record of such a plan names the version of a compiler (PLAN-96),
/// so each function is known to come from the module that it names. A plan
/// without source, one from a compiler that wrote no version, and a release
/// that this server has not compiled to the same plan (LIFE-97) get nothing.
pub(crate) fn vouch(store: &Store, plan: &mut InstalledPlan) -> HostResult<()> {
    let verified = plan.verified();
    if verified.executable().interface.transformations.is_empty() {
        return Ok(());
    }
    let source = installed_source(store, verified.hash())?;
    let version = source.and_then(|source| recorded_version(&source.compiler_version));
    if version.is_some_and(|version| version > 0) {
        plan.endorse_compiled()?;
    }
    Ok(())
}

/// Whether `bytes` are the ones that a plan's hash was made from. This build
/// can still fail to decode them.
pub(crate) fn intact(hash: PlanHash, bytes: &[u8]) -> bool {
    commonfabric_core_ir::bundle::content_hash(bytes) == hash.0
}

/// Decodes a plan for its declarations, and checks its hash.
pub(crate) fn declared(hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
    let plan = decode_executable(bytes).ok()?;
    (executable_hash(&plan).ok()? == hash).then(|| Declared::Decoded(plan.into()))
}

#[cfg(test)]
#[path = "verified/tests.rs"]
mod tests;
