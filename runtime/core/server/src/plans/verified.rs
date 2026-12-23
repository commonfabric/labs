//! Keeps verified plans in memory for the spaces that run them.
//!
//! A space decodes and verifies a plan before its first use of it. It then
//! runs the same copy for as long as the server keeps it. Spaces that hold
//! equal plans share one copy. Each of them still verifies the plan itself,
//! so the time of a first use does not show whether another space runs it.

use crate::{HostResult, exec_core::cursor, http::PlanAssets};
use axum::body::Bytes;
use commonfabric_core_exec::eval::indexed::SortedWindow;
use commonfabric_core_ir::plan::{
    ExecutablePlan, LineageId, PlanHash, QueryId, decode_executable, executable_hash,
};
use commonfabric_core_store::{binding::Store, instances::Instance};
use commonfabric_core_verify::{InstalledPlan, PlanRejection, VerifiedPlan};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

/// The memory that one server uses for plans that no session or request
/// holds at the moment.
const IDLE_BYTES: usize = 256 * 1024 * 1024;

/// The memory of a verified plan for each byte of its stored form.
const EXPANSION: usize = 16;

/// A verified plan with the bytes it was decoded from.
pub(crate) struct PlanAsset {
    pub(crate) bytes: Bytes,
    pub(crate) installed: InstalledPlan,
    windows: BTreeMap<QueryId, SortedWindow>,
    used: AtomicU64,
}

impl PlanAsset {
    pub(crate) fn new(bytes: Bytes, installed: InstalledPlan) -> Self {
        Self {
            bytes,
            windows: cursor::projected_windows(installed.verified().executable()),
            installed,
            used: Default::default(),
        }
    }

    pub(crate) fn verified(&self) -> VerifiedPlan<'_> {
        self.installed.verified()
    }

    /// The windows that the engine can read through an index.
    pub(crate) fn windows(&self) -> &BTreeMap<QueryId, SortedWindow> {
        &self.windows
    }

    fn cost(&self) -> usize {
        self.bytes.len() * EXPANSION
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
    plans: Mutex<BTreeMap<PlanHash, Arc<PlanAsset>>>,
}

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
            plans: Default::default(),
        }
    }

    fn touch(&self, plan: &PlanAsset) {
        let now = self.clock.fetch_add(1, Ordering::Relaxed);
        plan.used.store(now, Ordering::Relaxed);
    }

    /// Returns the copy that the server already has of an equal plan.
    fn share(&self, hash: PlanHash, plan: PlanAsset) -> Arc<PlanAsset> {
        let mut plans = self.plans.lock().expect("verified plans");
        let shared = match plans.get(&hash) {
            Some(known) if known.bytes == plan.bytes => known.clone(),
            _ => {
                let plan = Arc::new(plan);
                plans.insert(hash, plan.clone());
                plan
            }
        };
        self.touch(&shared);
        let removed = self.trim(&mut plans);
        // Freeing a large plan takes time that other spaces need not wait for.
        drop(plans);
        drop(removed);
        shared
    }

    /// Applies the limit to plans whose sessions have ended, and removes the
    /// plans that no open space has used.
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

    fn trim(&self, plans: &mut BTreeMap<PlanHash, Arc<PlanAsset>>) -> Vec<Arc<PlanAsset>> {
        let mut idle: Vec<_> = plans
            .iter()
            .filter(|(_, plan)| Arc::strong_count(plan) == 1)
            .map(|(&hash, plan)| (plan.used.load(Ordering::Relaxed), hash, plan.cost()))
            .collect();
        let mut held: usize = idle.iter().map(|(_, _, cost)| cost).sum();
        idle.sort_unstable();
        idle.into_iter()
            .map_while(|(_, hash, cost)| {
                (held > self.limit).then(|| {
                    held -= cost;
                    plans.remove(&hash)
                })
            })
            .flatten()
            .collect()
    }
}

/// The generation, the batch and the changes of other connections.
type Position = (u64, u64, i64);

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
    used: RefCell<BTreeMap<PlanHash, Weak<PlanAsset>>>,
    /// The lineage of each plan the store retains. The hash fixes it.
    lineages: RefCell<BTreeMap<PlanHash, LineageId>>,
    /// Plans that link no other one and did not pass the checks. The hash
    /// fixes that too.
    refused: RefCell<BTreeSet<PlanHash>>,
    roots: RefCell<Roots>,
}

impl SpacePlans {
    pub(crate) fn new(server: Arc<VerifiedPlans>) -> Self {
        Self {
            server,
            ..Default::default()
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
        let plan = self.server.share(hash, plan);
        let mut used = self.used.borrow_mut();
        used.retain(|_, plan| plan.strong_count() > 0);
        used.insert(hash, Arc::downgrade(&plan));
        plan
    }

    /// Verifies the plan in `bytes` if it links no other one. A plan that does
    /// is only decoded, and its hash is not checked.
    fn single(&self, hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
        if let Some(plan) = self.verified(hash, bytes) {
            return Some(Declared::Verified(plan));
        }
        if self.refused.borrow().contains(&hash) {
            return None;
        }
        let plan = decode_executable(bytes).ok()?;
        if !plan.sub_plans.is_empty() {
            return Some(Declared::Decoded(plan.into()));
        }
        match InstalledPlan::from_executable(plan, hash) {
            Ok(installed) => {
                let plan = PlanAsset::new(bytes.to_vec().into(), installed);
                Some(Declared::Verified(self.keep(hash, plan)))
            }
            Err(PlanRejection::HashMismatch) => None,
            Err(_) => {
                self.refused.borrow_mut().insert(hash);
                None
            }
        }
    }

    /// Verifies the plan in `bytes` against its hash. A plan that links others
    /// needs the imports of its installation in `store`.
    pub(crate) fn plan(
        &self,
        store: &Store,
        hash: PlanHash,
        bytes: &[u8],
    ) -> Option<Arc<PlanAsset>> {
        match self.single(hash, bytes)? {
            Declared::Verified(plan) => return Some(plan),
            Declared::Decoded(_) => {}
        }
        let assets = self.imports(store, hash).ok()?;
        assets
            .entries
            .get(&hash)
            .filter(|plan| plan.bytes == bytes)
            .cloned()
    }

    /// Reads a plan for its declarations. A plan that does not pass the checks
    /// of this server, such as an old version, still has them.
    pub(crate) fn declared(&self, store: &Store, hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
        if let Some(plan) = self.plan(store, hash, bytes) {
            return Some(Declared::Verified(plan));
        }
        declared(hash, bytes)
    }

    /// Does the same inside a snapshot, where the imports of a plan cannot be
    /// read. A plan that links others is verified before it runs.
    pub(crate) fn declared_in_snapshot(&self, hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
        match self.single(hash, bytes) {
            Some(Declared::Verified(plan)) => Some(Declared::Verified(plan)),
            _ => declared(hash, bytes),
        }
    }

    /// Returns a root with its imports and the configured providers.
    pub(crate) fn imports(&self, store: &Store, root: PlanHash) -> HostResult<Arc<PlanAssets>> {
        let position = store.plan_cache_position()?;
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
            let configured = self.configured(store)?;
            roots.providers = Some(configured.into_iter().map(|row| row.plan).collect());
        }
        let mut registered = roots.providers.clone().unwrap_or_default();
        registered.remove(&root);
        let assets = PlanAssets::linked(store, root, registered, self, &mut roots.current)?;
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
        })
    }

    /// Reads the configured instance of each lineage that the store retains a
    /// plan of.
    pub(crate) fn configured(&self, store: &Store) -> HostResult<Vec<Instance>> {
        let installed = store.installed_lineages()?;
        if installed.is_empty() {
            return Ok(vec![]);
        }
        let mut lineages = self.lineages.borrow_mut();
        let mut retained = BTreeSet::new();
        for hash in store.retained_plan_hashes()? {
            let lineage = match lineages.get(&hash) {
                Some(&lineage) => lineage,
                None => {
                    let bytes = store
                        .read(|s| s.plan_bytes(hash))?
                        .ok_or("Missing retained plan")?;
                    if let Some(plan) = self.verified(hash, &bytes) {
                        plan.header.lineage
                    } else {
                        let plan = decode_executable(&bytes)?;
                        if executable_hash(&plan)? != hash {
                            retained.insert(plan.header.lineage);
                            continue;
                        }
                        plan.header.lineage
                    }
                }
            };
            lineages.insert(hash, lineage);
            retained.insert(lineage);
        }
        installed
            .into_iter()
            .filter(|lineage| retained.contains(lineage))
            .filter_map(|lineage| crate::exec_core::install::configured(store, lineage).transpose())
            .collect()
    }

    /// Moves what is known of the store past a batch that leaves the
    /// installations as they are.
    pub(crate) fn advance(&self, generation: u64, batch: u64) {
        let position = &mut self.roots.borrow_mut().position;
        if let Some((known, last, _)) = position
            && *known == generation
            && last.checked_add(1) == Some(batch)
        {
            *last = batch;
        }
    }

    /// Reads the installations again before the next use of a root.
    pub(crate) fn forget_roots(&self) {
        self.roots.take();
    }
}

/// Decodes a plan for its declarations, and checks its hash.
pub(crate) fn declared(hash: PlanHash, bytes: &[u8]) -> Option<Declared> {
    let plan = decode_executable(bytes).ok()?;
    (executable_hash(&plan).ok()? == hash).then(|| Declared::Decoded(plan.into()))
}

#[cfg(test)]
#[path = "verified/tests.rs"]
mod tests;
