//! HTTP asset delivery and the authenticated binary session endpoint.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    future::Future,
    io::{self, IoSlice, Write},
    net::SocketAddr,
    path::PathBuf,
    pin::{Pin, pin},
    process::{Command, Stdio},
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{
        ConnectInfo, Path, Request, State, WebSocketUpgrade as RawUpgrade,
        ws::{Message, WebSocket as RawSocket},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    serve::Listener,
};
use commonfabric_core_abi::{
    session::{ClientKind, CoreSupport},
    source::{SaveResult, SourceMessage, SourceResult},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_ir::plan::{
    ExecutablePlan, LineageId, PlanHash, SubPlanTarget, TemplateNode, ViewId, decode_executable,
    decode_plan, encode_executable, executable_hash,
};
use commonfabric_core_store::{binding::Store, events::PrincipalId};
use commonfabric_core_verify::{InstalledPlan, PlanRejection};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::Serialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    HostResult,
    auth::{Auth, PROTOCOL, hex},
    compile::{CompileConfig, CompileError, CompilePool},
    directory::files::Location,
    exec_core::lookups,
    page_policy,
    plans::verified::{PlanAsset, SpacePlans, configured, intact, vouch},
    protocol::{ClientMessage, DecodeError, MAX_FRAME_BYTES},
};

#[path = "session/socket.rs"]
pub(crate) mod socket;

const WRITE_DEADLINE: Duration = Duration::from_secs(10);
const HTTP_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// The longest that the server waits for a picture from an outside address.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// The most downloads from outside addresses at once.
const MAX_DOWNLOADS: usize = 16;
/// The longest request that names an address. An address has at most 8192 bytes.
const MAX_ADDRESS_BYTES: usize = 10_000;
const LINGER_TIMEOUT: Duration = Duration::from_secs(2);
const LINGER_IDLE_TIMEOUT: Duration = Duration::from_millis(500);
const LINGER_MAX_BYTES: usize = 8 * 1024 * 1024;

/// Verified plans and their dependencies for an embedded execution core.
#[derive(Default)]
pub struct PlanAssets {
    pub(crate) entries: BTreeMap<PlanHash, Arc<PlanAsset>>,
    pub(crate) order: Vec<PlanHash>,
    pub(crate) libraries: BTreeSet<PlanHash>,
    pub(crate) registered: BTreeSet<PlanHash>,
    /// The plans that a directory runs instances of and this build refuses.
    pub(crate) refused: BTreeMap<PlanHash, LineageId>,
}

/// A plan on its way into a [`PlanAssets`].
enum Pending {
    Verified(Arc<PlanAsset>),
    Decoded(Vec<u8>, Box<ExecutablePlan>),
}

impl Pending {
    fn executable(&self) -> &ExecutablePlan {
        match self {
            Self::Verified(plan) => plan,
            Self::Decoded(_, plan) => plan,
        }
    }

    fn imports(&self) -> impl Iterator<Item = PlanHash> {
        let plans = &self.executable().sub_plans;
        plans.values().filter_map(|sub| match sub.target {
            SubPlanTarget::Plan { hash } => Some(hash),
            SubPlanTarget::Reference { .. } => None,
        })
    }
}

/// The native compiler writes named files alongside the executable hashes.
#[derive(serde::Deserialize)]
struct Manifest {
    root: Artifact,
    links: Vec<Artifact>,
}

#[derive(serde::Deserialize)]
struct Artifact {
    plan: PathBuf,
    #[serde(rename = "planHash")]
    hash: String,
}

impl Manifest {
    fn paths(dir: &std::path::Path, root: PlanHash) -> HostResult<BTreeMap<PlanHash, PathBuf>> {
        let manifest: Self = serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)?;
        if manifest.root.hash != hex(&root.0) {
            return Err("Configured manifest root mismatch".into());
        }
        let mut paths = BTreeMap::new();
        for artifact in manifest.links.into_iter().chain([manifest.root]) {
            let hash =
                PlanHash(crate::auth::decode_hex(&artifact.hash).ok_or("Invalid artifact hash")?);
            let path = dir.join(&artifact.plan);
            if artifact.plan.file_name() != Some(artifact.plan.as_os_str())
                || artifact.plan.extension().is_none_or(|ext| ext != "plan")
                || path.is_symlink()
                || paths.insert(hash, path).is_some()
            {
                return Err("Invalid plan manifest".into());
            }
        }
        Ok(paths)
    }
}

/// Finds a plan that the store keeps only with a release or in the installation
/// descriptor of a visited lineage, or that only a branch has.
#[derive(Default)]
struct Links {
    lineages: Vec<LineageId>,
    imports: Vec<Vec<u8>>,
}

impl Links {
    fn find(
        &mut self,
        store: &Store,
        hash: PlanHash,
        plans: &SpacePlans,
    ) -> HostResult<Option<Vec<u8>>> {
        for lineage in self.lineages.drain(..) {
            if let Some(bytes) = store.installation(lineage)? {
                self.imports
                    .extend(crate::exec_core::install::imports(&bytes)?);
            }
        }
        for data in &self.imports {
            if plans.verified(hash, data).is_some() {
                return Ok(Some(data.clone()));
            }
        }
        if let Ok(Some(bytes)) =
            commonfabric_core_exec::space_instance::following::release_bytes(store, hash)
        {
            return Ok(Some(bytes));
        }
        for data in &self.imports {
            if intact(hash, data) {
                return Ok(Some(data.clone()));
            }
        }
        Ok(None)
    }
}

impl PlanAssets {
    /// Describes the parts of `plan`, whose imports are here.
    pub(crate) fn parts(&self, plan: &ExecutablePlan) -> lookups::Parts {
        lookups::in_parts(plan, |hash| {
            let part = self.entries.get(&hash)?;
            Some((&***part, &part.parts))
        })
    }

    /// Loads compiled plan files, resolving imports against the supplied files.
    pub fn load(paths: &[PathBuf]) -> HostResult<Self> {
        Self::with_libraries(paths, &[])
    }

    /// Registers libraries without advertising them as browser roots.
    pub fn with_libraries(paths: &[PathBuf], libraries: &[PathBuf]) -> HostResult<Self> {
        Self::bundle(
            paths
                .iter()
                .chain(libraries)
                .cloned()
                .map(|p| (p, None))
                .collect(),
            None,
            libraries,
            &[],
        )
    }

    pub fn catalog(
        dir: &std::path::Path,
        root: PlanHash,
        libraries: &[PlanHash],
    ) -> HostResult<Self> {
        let manifest = if dir.join(format!("{}.plan", hex(&root.0))).try_exists()? {
            BTreeMap::new()
        } else {
            Manifest::paths(dir, root)?
        };
        let path = |hash: PlanHash| {
            manifest
                .get(&hash)
                .cloned()
                .unwrap_or_else(|| dir.join(format!("{}.plan", hex(&hash.0))))
        };
        let paths = std::iter::once(root)
            .chain(libraries.iter().copied())
            .map(|hash| (path(hash), Some(hash)))
            .collect();
        let mut assets = Self::bundle(paths, Some(&path), &[], libraries)?;
        assets
            .libraries
            .extend(assets.entries.keys().filter(|&&h| h != root));
        if assets.libraries.contains(&root) {
            return Err("Root is an imported library".into());
        }
        Ok(assets)
    }

    fn bundle(
        mut paths: Vec<(PathBuf, Option<PlanHash>)>,
        resolve: Option<&dyn Fn(PlanHash) -> PathBuf>,
        libraries: &[PathBuf],
        registered: &[PlanHash],
    ) -> HostResult<Self> {
        let mut pending = BTreeMap::new();
        let mut assets = Self::default();
        assets.registered.extend(registered);
        while let Some((path, expected)) = paths.pop() {
            if expected.is_some_and(|id| pending.contains_key(&id)) {
                continue;
            }
            let bytes = fs::read(&path)?;
            let executable = match decode_plan(&bytes) {
                Ok(plan) => plan.executable,
                Err(_) => decode_executable(&bytes)?,
            };
            let hash = executable_hash(&executable)?;
            if libraries.contains(&path) {
                assets.registered.insert(hash);
                assets.libraries.insert(hash);
            }
            if expected.is_some_and(|id| id != hash) {
                return Err("Configured plan hash mismatch".into());
            }
            for sub in executable.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target
                    && assets.libraries.insert(hash)
                    && let Some(resolve) = resolve
                {
                    paths.push((resolve(hash), Some(hash)));
                }
            }
            pending.insert(hash, Pending::Decoded(bytes, executable.into()));
        }
        Self::verify(assets, pending, None)
    }

    /// Verifies the decoded plans after their imports. A plan of a space that
    /// this build refuses stays out, with every plan that links it. A refused
    /// plan of a catalog is an error. A catalog has no store, and none of its
    /// plans has a source record.
    fn verify(
        mut assets: Self,
        mut pending: BTreeMap<PlanHash, Pending>,
        space: Option<(&SpacePlans, &Store)>,
    ) -> HostResult<Self> {
        let store = space.map(|(_, store)| store);
        let space = space.map(|(plans, _)| plans);
        let refusal = |hash| space.and_then(|plans| plans.refusal(hash));
        while !pending.is_empty() {
            let ready = pending
                .iter()
                .find(|(_, plan)| {
                    plan.imports()
                        .all(|hash| assets.entries.contains_key(&hash) || refusal(hash).is_some())
                })
                .map(|(&hash, _)| hash)
                .ok_or("An installed plan has an unresolved import")?;
            let plan = pending.remove(&ready).expect("ready plan exists");
            let mut imports: Vec<_> = plan.imports().collect();
            imports.sort_unstable();
            imports.dedup();
            let (bytes, executable) = match plan {
                Pending::Verified(asset) => {
                    assets.order.push(ready);
                    assets.entries.insert(ready, asset);
                    continue;
                }
                Pending::Decoded(bytes, executable) => (bytes, executable),
            };
            if let Some(plans) = space
                && let Some((import, reason)) = imports
                    .iter()
                    .find_map(|&hash| Some((hash, refusal(hash)?)))
            {
                plans.refuse_importer(ready, import, reason);
                continue;
            }
            let imports: Vec<_> = imports
                .iter()
                .map(|hash| &*assets.entries[hash].installed)
                .collect();
            #[cfg(feature = "measure")]
            crate::directory::measurement::record(
                crate::directory::measurement::Observation::PlanVerification,
            );
            let mut installed = match InstalledPlan::install_with_imports(
                &encode_executable(&executable)?,
                ready,
                &imports,
            ) {
                Ok(installed) => installed,
                Err(reason) => match space {
                    Some(plans) if reason != PlanRejection::HashMismatch => {
                        plans.refuse(ready, reason);
                        continue;
                    }
                    _ => return Err(reason.into()),
                },
            };
            if let Some(store) = store {
                vouch(store, &mut installed)?;
            }
            let parts = assets.parts(installed.verified().executable());
            let asset = PlanAsset::new(bytes.into(), installed, parts);
            let asset = match space {
                Some(plans) => plans.keep(ready, asset),
                None => Arc::new(asset),
            };
            assets.order.push(ready);
            assets.entries.insert(ready, asset);
        }
        for (&hash, asset) in &assets.entries {
            let plan = asset.installed.verified().executable();
            for sub in plan.sub_plans.values() {
                let target = match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { interface } => assets.provider(interface),
                };
                if let Some(child) = target.filter(|&id| id != hash) {
                    assets.libraries.insert(child);
                    // A linked declaration from this compilation takes its
                    // inputs from the parent. Even an explicit library listing
                    // cannot grant it a second instance of the same lineage.
                    let imported = assets.entries[&child].installed.verified();
                    if imported.executable().header.lineage == plan.header.lineage {
                        assets.registered.remove(&child);
                    }
                }
            }
        }
        Ok(assets)
    }

    /// Rehydrates the installed versions from the space's retained executables.
    /// Catalog assets can be shared by spaces at different durable positions.
    pub(crate) fn current(self: &Arc<Self>, store: &Store) -> HostResult<Arc<Self>> {
        let mut replacements = BTreeMap::new();
        for (&hash, asset) in self.installed_plans() {
            let lineage = asset.installed.verified().header.lineage;
            if let Some(row) = crate::exec_core::install::configured(store, lineage)?
                && row.plan != hash
                && store
                    .succession_history(lineage)?
                    .last()
                    .is_some_and(|(latest, _)| *latest == row.plan)
            {
                replacements.insert(hash, row.plan);
            }
        }
        if replacements.is_empty() {
            return Ok(self.clone());
        }
        let mut next = Self {
            refused: self.refused.clone(),
            ..Default::default()
        };
        let mut stack = Vec::new();
        for (&hash, _) in self.installed_plans() {
            let version = *replacements.get(&hash).unwrap_or(&hash);
            if self.registered.contains(&hash) {
                next.registered.insert(version);
                next.libraries.insert(version);
            }
            stack.push(version);
        }
        let plans = SpacePlans::default();
        let next = self.hydrate(
            store,
            next,
            stack.clone(),
            Links::default(),
            &plans,
            &mut BTreeSet::new(),
        )?;
        match stack.into_iter().find_map(|hash| plans.refusal(hash)) {
            Some(reason) => Err(reason.into()),
            None => Ok(Arc::new(next)),
        }
    }

    /// Resolves the live top-level plans and their imports at the writer cut.
    /// The plans that this build refuses are named in `refused`.
    pub(crate) fn directory(
        space: &commonfabric_core_exec::space_instance::SpaceInstance,
        root: Option<commonfabric_core_store::instances::Instance>,
        retained: &SpacePlans,
    ) -> HostResult<Arc<Self>> {
        let store = space.store();
        let root =
            root.filter(|row| crate::exec_core::install::primary(space, row.lineage, row.plan));
        let mut plans = BTreeMap::<PlanHash, BTreeSet<Id>>::new();
        let mut lineages = BTreeMap::new();
        if let Some(row) = root {
            plans.entry(row.plan).or_default().insert(row.id);
            lineages.insert(row.plan, row.lineage);
        }
        store.read(|snapshot| {
            for view in space.rule_instances().filter(|v| v.owning_row.is_none()) {
                if let Some(row) = snapshot.instance(view.instance_id)?
                    && crate::exec_core::install::primary(space, row.lineage, row.plan)
                {
                    plans.entry(row.plan).or_default().insert(row.id);
                    lineages.insert(row.plan, row.lineage);
                }
            }
            Ok(())
        })?;
        if plans.is_empty() {
            return Err("Missing directory plan".into());
        }
        let mut next = Self::default();
        let mut stack: Vec<_> = plans.keys().copied().collect();
        for row in configured(store)? {
            // The store still has the instance of a removed root.
            if Some(row.plan) == root.map(|r| r.plan) || space.removed_instance(row.id) {
                continue;
            }
            stack.push(row.plan);
            lineages.insert(row.plan, row.lineage);
            next.registered.insert(row.plan);
            // A configured library receives its arguments from its parent.
            // Only an independent instance of that plan also needs a root.
            if let Some(ids) = plans.get_mut(&row.plan) {
                ids.remove(&row.id);
            }
        }
        // The descriptor of a refused root can hold an import that another
        // plan needs.
        let links = Links {
            lineages: lineages.values().copied().collect(),
            ..Default::default()
        };
        let mut current = BTreeSet::new();
        let mut assets =
            Self::default().hydrate(store, next, stack, links, retained, &mut current)?;
        lineages.retain(|hash, _| !assets.entries.contains_key(hash));
        assets.refused = lineages;
        // A live instance can also supply an import to another root.
        assets
            .libraries
            .retain(|id| plans.get(id).is_none_or(BTreeSet::is_empty));
        Ok(Arc::new(assets))
    }

    pub(crate) fn from_store(store: &Store, root: PlanHash) -> HostResult<Arc<Self>> {
        SpacePlans::default().imports(store, root)
    }

    /// Loads the plan `root` as a server that opens `store` does, and returns
    /// the exports about which that server gives evidence.
    #[doc(hidden)]
    pub fn endorsed_for_testing_only(store: &Store, root: PlanHash) -> HostResult<Vec<String>> {
        Ok(Self::from_store(store, root)?.entries[&root].endorsed())
    }

    /// Resolves a root and the configured providers with all of their imports.
    /// `current` names the plans whose stored bytes need no new comparison, and
    /// `private` holds the bytes of plans that the store may lack. A refused
    /// root is an error. A refused provider only stays out.
    pub(crate) fn linked(
        store: &Store,
        root: PlanHash,
        registered: BTreeSet<PlanHash>,
        plans: &SpacePlans,
        current: &mut BTreeSet<PlanHash>,
        private: Vec<Vec<u8>>,
    ) -> HostResult<Self> {
        let stack = [root].into_iter().chain(registered.clone()).collect();
        let next = Self {
            registered,
            ..Default::default()
        };
        let known = Self {
            entries: plans.on_branch(root),
            ..Default::default()
        };
        let links = Links {
            lineages: vec![],
            imports: private,
        };
        let assets = known.hydrate(store, next, stack, links, plans, current)?;
        match plans.refusal(root) {
            Some(reason) => Err(reason.into()),
            None => Ok(assets),
        }
    }

    /// Reads and verifies the plans in `stack` with their imports. `plans`
    /// records the ones that this build refuses.
    fn hydrate(
        &self,
        store: &Store,
        mut next: Self,
        mut stack: Vec<PlanHash>,
        mut links: Links,
        plans: &SpacePlans,
        current: &mut BTreeSet<PlanHash>,
    ) -> HostResult<Self> {
        let mut pending = BTreeMap::new();
        while let Some(hash) = stack.pop() {
            if pending.contains_key(&hash) || plans.refusal(hash).is_some() {
                continue;
            }
            let known = self.entries.get(&hash).cloned();
            let plan = match known.or_else(|| plans.current(hash, current)) {
                Some(asset) => Pending::Verified(asset),
                None => {
                    let bytes = match store.read(|s| s.plan_bytes(hash))? {
                        Some(bytes) => bytes,
                        None => links
                            .find(store, hash, plans)?
                            .ok_or("Missing installed plan")?,
                    };
                    let plan = match plans.verified(hash, &bytes) {
                        Some(asset) => Pending::Verified(asset),
                        None => {
                            let plan = match decode_plan(&bytes) {
                                Ok(plan) => plan.executable,
                                Err(_) => match decode_executable(&bytes) {
                                    Ok(plan) => plan,
                                    Err(reason) if intact(hash, &bytes) => {
                                        plans.refuse(hash, reason.into());
                                        continue;
                                    }
                                    Err(damage) => return Err(damage.into()),
                                },
                            };
                            if executable_hash(&plan)? != hash {
                                return Err("Installed plan hash mismatch".into());
                            }
                            Pending::Decoded(bytes, plan.into())
                        }
                    };
                    current.insert(hash);
                    plan
                }
            };
            links.lineages.push(plan.executable().header.lineage);
            for sub in plan.executable().sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target {
                    next.libraries.insert(hash);
                    stack.push(hash);
                }
            }
            pending.insert(hash, plan);
        }
        Self::verify(next, pending, Some((plans, store)))
    }

    pub(crate) fn provider(
        &self,
        interface: commonfabric_core_ir::plan::InterfaceId,
    ) -> Option<PlanHash> {
        let mut providers = self.entries.iter().filter(|(_, asset)| {
            asset
                .installed
                .verified()
                .executable()
                .interface
                .provides
                .contains_key(&interface)
        });
        let (&hash, _) = providers.next()?;
        providers.next().is_none().then_some(hash)
    }

    pub(crate) fn roots(&self) -> impl Iterator<Item = (&PlanHash, &Arc<PlanAsset>)> {
        self.entries
            .iter()
            .filter(|(id, _)| !self.libraries.contains(id))
    }

    pub(crate) fn root(&self, id: PlanHash) -> Option<&Arc<PlanAsset>> {
        self.entries
            .get(&id)
            .filter(|_| !self.libraries.contains(&id))
    }

    /// Only an explicitly registered library with its own lineage gets
    /// independent durable state and exported event targets.
    pub(crate) fn installed_plan(&self, hash: PlanHash) -> Option<&Arc<PlanAsset>> {
        self.entries
            .get(&hash)
            .filter(|_| !self.libraries.contains(&hash) || self.registered.contains(&hash))
    }

    pub(crate) fn installed_plans(&self) -> impl Iterator<Item = (&PlanHash, &Arc<PlanAsset>)> {
        self.order
            .iter()
            .filter_map(|hash| self.installed_plan(*hash).map(|asset| (hash, asset)))
    }

    /// Resolves the plans a client without a cache would receive (CLIENT-57).
    pub(crate) fn delivery_hashes(
        &self,
        roots: impl IntoIterator<Item = PlanHash>,
    ) -> HostResult<BTreeSet<PlanHash>> {
        self.dependencies(roots, true)
    }

    /// The same without the patterns of which only a handler makes instances.
    /// They are no parts of a page.
    pub(crate) fn part_hashes(
        &self,
        roots: impl IntoIterator<Item = PlanHash>,
    ) -> HostResult<BTreeSet<PlanHash>> {
        self.dependencies(roots, false)
    }

    fn dependencies(
        &self,
        roots: impl IntoIterator<Item = PlanHash>,
        with_made: bool,
    ) -> HostResult<BTreeSet<PlanHash>> {
        let mut pending = roots.into_iter().collect::<Vec<_>>();
        let mut seen = BTreeSet::new();
        while let Some(hash) = pending.pop() {
            if !seen.insert(hash) {
                continue;
            }
            let asset = self.entries.get(&hash).ok_or("Unknown plan dependency")?;
            let plan = asset.installed.verified().executable();
            let made = (!with_made).then(|| lookups::made(plan));
            for (id, sub) in &plan.sub_plans {
                if let SubPlanTarget::Plan { hash } = sub.target
                    && made.as_ref().is_none_or(|made| !made.contains(id))
                {
                    pending.push(hash);
                }
            }
        }
        Ok(seen)
    }

    /// Whether a page of the plan `hash` can mount an instance that it names.
    /// A part that names an instance contract counts, because it can mount or
    /// read what the page passes to it.
    pub(crate) fn mounts_instances(&self, hash: PlanHash) -> Option<bool> {
        let page = self.entries.get(&hash)?.installed.verified();
        let parts = self.part_hashes([hash]).ok()?;
        Some(
            crate::exec_core::window::mounts_instances(&page)
                || parts.iter().filter(|part| **part != hash).any(|part| {
                    let part = self.entries[part].installed.verified();
                    !part.interface.requires.is_empty()
                }),
        )
    }

    pub(crate) fn delivery(
        &self,
        roots: impl IntoIterator<Item = PlanHash>,
        held: &[[u8; 32]],
    ) -> HostResult<Vec<commonfabric_core_exec::client::PlanBytes>> {
        let seen = self.delivery_hashes(roots)?;
        self.order
            .iter()
            .filter(|h| seen.contains(*h) && !held.contains(&h.0))
            .map(|&hash| {
                Ok(commonfabric_core_exec::client::PlanBytes {
                    hash,
                    bytes: encode_executable(
                        self.entries[&hash].installed.verified().executable(),
                    )?,
                })
            })
            .collect()
    }

    /// Installs the verified executables when the worker opens its store.
    pub fn install(&self, store: &mut Store) -> HostResult<()> {
        let imports = self
            .entries
            .iter()
            .filter(|(hash, _)| self.installed_plan(**hash).is_none())
            .map(|(hash, asset)| {
                Ok((
                    *hash,
                    encode_executable(asset.installed.verified().executable())?,
                ))
            })
            .collect::<HostResult<Vec<_>>>()?;
        commonfabric_core_exec::space_instance::following::retain_imports(store, imports)?;
        for (hash, asset) in self.installed_plans() {
            let plan = asset.installed.verified().executable();
            if store.active_plan(plan.header.lineage)? != Some(*hash) {
                store.install_plan(plan)?;
            }
        }
        Ok(())
    }
}

/// The public directory contains a current manifest and immutable copies of
/// its inventory. Only verified bytes enter a running listener's snapshot.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildManifest {
    identifier: String,
    formats: Vec<u32>,
    profiles: Vec<String>,
    files: Vec<BuildFile>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildFile {
    name: String,
    path: String,
    sha256: String,
    length: usize,
    content_type: String,
}

const BUILD_FILES: [(&str, &str); 5] = [
    ("commonfabric_core_wasm.wasm", "application/wasm"),
    ("index.html", "text/html;charset=utf-8"),
    ("main.js", "text/javascript"),
    ("map.js", "text/javascript"),
    ("worker.js", "text/javascript"),
];

/// The first startup without a previously active build starts its grace
/// period. Later restarts keep the same deadline, even if the policy changed.
#[derive(Serialize, serde::Deserialize, PartialEq)]
struct Retention {
    lifetime_ms: u64,
    until: Option<u64>,
}

#[derive(Default)]
struct Builds {
    files: BTreeMap<String, Asset>,
    roots: BTreeMap<String, String>,
    listed: Vec<crate::lifecycle::Build>,
}

#[derive(Clone)]
struct Asset {
    media: &'static str,
    bytes: Bytes,
    gzip: Bytes,
    /// Content security policy of an HTML file.
    policy: Option<HeaderValue>,
}

impl Asset {
    // Compress the verified snapshot once during registration. No request
    // opens a file or asks a compressor to read a mutable asset path.
    fn new(media: &'static str, bytes: Bytes) -> HostResult<Self> {
        let policy = media
            .starts_with("text/html")
            .then(|| page_policy::shell(&bytes))
            .transpose()?;
        let mut child = Command::new("gzip")
            .env_clear()
            .args(["-n", "-9", "-c"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped compressor input");
        let output = std::thread::scope(|scope| -> HostResult<_> {
            let input = &bytes;
            let writer = scope.spawn(move || stdin.write_all(input));
            let output = child.wait_with_output()?;
            writer.join().expect("compressor input")?;
            Ok(output)
        })?;
        if !output.status.success() {
            return Err("Asset compression failed".into());
        }
        Ok(Self {
            media,
            bytes,
            gzip: output.stdout.into(),
            policy,
        })
    }
}

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

fn manifest_path(hash: &str) -> String {
    format!("/assets/{hash}/build-manifest.json")
}

fn asset_bytes(dir: &std::path::Path, path: &str) -> HostResult<Bytes> {
    let file = dir.join(
        path.strip_prefix('/')
            .ok_or("Expected absolute asset path")?,
    );
    if file.canonicalize()? != file || !file.is_file() {
        return Err("Invalid build asset location".into());
    }
    Ok(fs::read(file)?.into())
}

impl Builds {
    fn register(
        &mut self,
        dir: &std::path::Path,
        path: &str,
        primary: bool,
        previous: Option<&Self>,
    ) -> HostResult<crate::lifecycle::Build> {
        let hash = path
            .strip_prefix("/assets/")
            .and_then(|p| p.strip_suffix("/build-manifest.json"))
            .filter(|h| crate::auth::decode_hex::<32>(h).is_some())
            .ok_or("Invalid build manifest location")?;
        let bytes = asset_bytes(dir, path)?;
        let manifest: BuildManifest = serde_json::from_slice(&bytes)?;
        if digest(&bytes) != hash
            || manifest.identifier.is_empty()
            || manifest.formats.is_empty()
            || manifest.formats.contains(&0)
            || manifest.profiles.is_empty()
            || manifest
                .profiles
                .iter()
                .any(|p| crate::auth::decode_hex::<32>(p).is_none())
            || !matches!(manifest.files.len(), 4 | 5)
        {
            return Err("Invalid build manifest".into());
        }
        if primary {
            #[derive(serde::Deserialize)]
            struct Support {
                formats: Vec<u32>,
                profiles: Vec<String>,
            }
            let support: Support =
                serde_json::from_str(include_str!("../../browser-support.json"))?;
            if manifest.formats != support.formats || manifest.profiles != support.profiles {
                return Err("Unsupported browser build".into());
            }
            self.roots
                .insert("/build-manifest.json".into(), path.into());
        }
        // A retained four-file build has no lazy map module.
        let has_map = manifest.files.len() == BUILD_FILES.len();
        let expected = BUILD_FILES
            .into_iter()
            .filter(|(name, _)| has_map || *name != "map.js");
        for (file, (name, media)) in manifest.files.into_iter().zip(expected) {
            if file.name != name
                || file.content_type != media
                || file.length == 0
                || crate::auth::decode_hex::<32>(&file.sha256).is_none()
                || file.path != format!("/assets/{}/{name}", file.sha256)
            {
                return Err("Invalid build file".into());
            }
            if primary {
                self.roots.insert(format!("/{name}"), file.path.clone());
            }
            let data = match self.files.entry(file.path.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    if let Some(asset) = previous.and_then(|old| old.files.get(&file.path)) {
                        entry.insert(asset.clone())
                    } else {
                        let data = asset_bytes(dir, &file.path)?;
                        if digest(&data) != file.sha256 {
                            return Err("Build file digest mismatch".into());
                        }
                        entry.insert(Asset::new(media, data)?)
                    }
                }
            };
            if data.bytes.len() != file.length {
                return Err("Build file length mismatch".into());
            }
        }
        let asset = match previous.and_then(|old| old.files.get(path)) {
            Some(asset) => asset.clone(),
            None => Asset::new("application/json", bytes)?,
        };
        self.files.insert(path.into(), asset);
        Ok(crate::lifecycle::Build {
            identifier: manifest.identifier,
            formats: manifest.formats,
            profiles: manifest.profiles,
            manifest: path.into(),
        })
    }

    /// Publishes the current build first. Explicit registrations follow in
    /// operator order. Retired manifests stay pinned across process restarts.
    fn load(
        dir: &std::path::Path,
        config: &crate::lifecycle::SessionConfig,
        previous: Option<&Self>,
    ) -> HostResult<Self> {
        let mut builds = Self::default();
        let mut paths = Vec::new();
        if dir.join("build-manifest.json").try_exists()? {
            let bytes = asset_bytes(dir, "/build-manifest.json")?;
            paths.push(manifest_path(&digest(&bytes)));
        }

        for build in &config.builds {
            if !paths.contains(&build.manifest) {
                paths.push(build.manifest.clone());
            }
        }
        let index = dir.join("assets/retained.json");
        let active = paths.len();
        let mut retained: BTreeMap<String, Retention> = if index.try_exists()? {
            serde_json::from_slice(&asset_bytes(dir, "/assets/retained.json")?)?
        } else {
            BTreeMap::new()
        };
        let now = crate::lifecycle::now();
        let mut changed = false;
        for path in &paths {
            let lifetime = config.lifetime_ms.saturating_add(config.valid_for_ms);
            let entry = Retention {
                lifetime_ms: retained
                    .get(path)
                    .map_or(lifetime, |old| old.lifetime_ms.max(lifetime)),
                until: None,
            };
            if retained.get(path) != Some(&entry) {
                retained.insert(path.clone(), entry);
                changed = true;
            }
        }
        retained.retain(|path, entry| {
            if paths.contains(path) {
                return true;
            }
            let until = entry.until.get_or_insert_with(|| {
                changed = true;
                now.saturating_add(entry.lifetime_ms)
            });
            if now >= *until {
                changed = true;
                return false;
            }
            paths.push(path.clone());
            true
        });
        // The manifest itself supplies all advertised metadata.
        for (index, path) in paths.into_iter().enumerate() {
            let build = builds.register(dir, &path, index == 0 && active > 0, previous)?;
            builds.listed.push(build);
        }
        if changed {
            let file = tempfile::NamedTempFile::new_in(dir.join("assets"))?;
            serde_json::to_writer(file.as_file(), &retained)?;
            file.as_file().sync_all()?;
            file.persist(index)?;
        }

        Ok(builds)
    }
}

/// An explicit gzip preference overrides the wildcard, including a refusal.
fn accepts_gzip(headers: &HeaderMap) -> bool {
    let mut wildcard = false;
    for token in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
    {
        let mut parts = token.split(';');
        let name = parts.next().unwrap().trim();
        let enabled = parts.all(|parameter| {
            parameter
                .trim()
                .split_once('=')
                .is_some_and(|(key, value)| {
                    key.trim().eq_ignore_ascii_case("q")
                        && value
                            .trim()
                            .parse::<f32>()
                            .is_ok_and(|q| q > 0.0 && q <= 1.0)
                })
        });
        if name.eq_ignore_ascii_case("gzip") {
            return enabled;
        }
        if name == "*" {
            wildcard = enabled;
        }
    }
    wildcard
}

impl HttpState {
    /// The authority at which clients open the deployment's sessions.
    pub(crate) fn authority(&self) -> String {
        self.auth
            .deployment
            .config
            .authority
            .clone()
            .unwrap_or_else(|| self.address.to_string())
    }

    /// Serializes development publications. A failed validation keeps the
    /// previous signed inventory and its files available as a unit.
    async fn inventory(self: &Arc<Self>) -> Arc<Builds> {
        if self.auth.dev_reload {
            let state = self.clone();
            return tokio::task::spawn_blocking(move || {
                let mut active = state.builds.lock().expect("browser builds");
                let current = active
                    .roots
                    .get("/build-manifest.json")
                    .and_then(|path| active.files.get(path));
                if let Ok(bytes) = asset_bytes(&state.static_dir, "/build-manifest.json")
                    && current.is_none_or(|asset| asset.bytes != bytes)
                {
                    match Builds::load(
                        &state.static_dir,
                        &state.auth.deployment.config,
                        Some(&active),
                    ) {
                        Ok(next) => *active = Arc::new(next),
                        Err(error) => {
                            crate::auth::log_error("Browser build reload failed", error);
                        }
                    }
                }
                active.clone()
            })
            .await
            .expect("browser build loader");
        }
        self.builds.lock().expect("browser builds").clone()
    }
}

/// Shares the deployment's signer and live feature registry with the new listing.
async fn description(State(state): State<Arc<HttpState>>, headers: HeaderMap) -> Response {
    if !state.auth.dev_reload {
        return socket::description(State(state), headers).await;
    }
    let Some(authority) = socket::authority(&state, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let deployment = &state.auth.deployment;
    let snapshot = crate::lifecycle::Deployment {
        system_patterns: deployment.system_patterns,
        key: deployment.key.clone(),
        sessions: deployment.sessions.clone(),
        config: crate::lifecycle::SessionConfig {
            builds: state.inventory().await.listed.clone(),
            valid_for_ms: deployment.config.valid_for_ms,
            server_build: deployment.config.server_build.clone(),
            ..Default::default()
        },
    };
    match snapshot.description(&authority) {
        Some(body) => ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn build_asset(State(state): State<Arc<HttpState>>, request: Request) -> Response {
    if !matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let builds = state.inventory().await;
    let path = request.uri().path();
    let (key, cache) = match builds.roots.get(path) {
        Some(key) => (key.as_str(), "no-store"),
        None if path.starts_with("/assets/") => (path, "public, max-age=31536000, immutable"),
        None if navigation(path, request.headers()) => (
            builds.roots.get("/index.html").map_or("", String::as_str),
            "no-store",
        ),
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    let Some(asset) = builds.files.get(key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let gzip = accepts_gzip(request.headers());
    let mut response = (
        [
            (header::CONTENT_TYPE, asset.media),
            (header::CACHE_CONTROL, cache),
            (header::VARY, "Accept-Encoding"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        if gzip {
            asset.gzip.clone()
        } else {
            asset.bytes.clone()
        },
    )
        .into_response();
    if let Some(policy) = &asset.policy {
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_SECURITY_POLICY, policy.clone());
        // Opening a page tells no other site where it was opened from, and the
        // browser looks up the host of a link only for a press (CLIENT-110).
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        headers.insert(
            header::X_DNS_PREFETCH_CONTROL,
            HeaderValue::from_static("off"),
        );
    }
    if gzip {
        response
            .headers_mut()
            .insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
    }
    response
}

/// The methods of a route that a page on a listed host origin uses from its
/// own origin: the description and the build, which carry no credential, and
/// the requests that carry a session token in a header (CONN-13).
fn cross_origin_methods(path: &str) -> Option<&'static str> {
    let plan_file = path.strip_prefix("/spaces/").is_some_and(|rest| {
        let mut parts = rest.splitn(5, '/');
        matches!((parts.next(),parts.next(),parts.next(),parts.next(),parts.next()),
            (Some(space),Some("plans"),Some(hash),Some("files"),Some(file))
                if !space.is_empty() && !hash.is_empty() && !file.is_empty())
    });
    let bootstrap = path
        .strip_prefix("/spaces/")
        .and_then(|rest| rest.strip_suffix("/api/bootstrap"))
        .is_some_and(|space| !space.is_empty() && !space.contains('/'));
    match path {
        "/.well-known/cf-server" | "/build-manifest.json" => Some("GET"),
        "/api/upload" | "/api/upload/address" | "/api/fetch" => Some("POST"),
        _ if path.starts_with("/assets/") || bootstrap || plan_file => Some("GET"),
        _ => None,
    }
}

/// Lets a page on a listed host origin read the routes in
/// `cross_origin_methods`, and answers its preflight for the requests that
/// carry a token. A response to any other origin has no access-control
/// header, so a browser withholds it from that page. The session socket
/// checks the origin itself, in `socket::authority`.
async fn cross_origin(
    State(state): State<Arc<HttpState>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(methods) = cross_origin_methods(request.uri().path()) else {
        return next.run(request).await;
    };
    let headers = request.headers();
    let listed = (headers.get_all(header::ORIGIN).iter().count() == 1)
        .then(|| headers.get(header::ORIGIN))
        .flatten()
        .filter(|origin| {
            origin
                .to_str()
                .is_ok_and(|o| state.auth.admits_host_origin(o))
        })
        .cloned();
    let mut response = match (&listed, request.method()) {
        (Some(_), &Method::OPTIONS) => {
            let mut preflight = StatusCode::NO_CONTENT.into_response();
            let h = preflight.headers_mut();
            h.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static(methods),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("authorization, content-type, x-cf-space"),
            );
            h.insert(
                header::ACCESS_CONTROL_MAX_AGE,
                HeaderValue::from_static("600"),
            );
            preflight
        }
        _ => next.run(request).await,
    };
    let h = response.headers_mut();
    // Shared caches keep an asset for a year, so the copy for one origin
    // must not answer another.
    h.append(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = listed {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        h.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("retry-after"),
        );
    }
    response
}

fn navigation(path: &str, headers: &HeaderMap) -> bool {
    let mut segments = path.trim_start_matches('/').split('/');
    match segments.next().unwrap_or_default() {
        "" | "join" => true,
        ".embed" => segments.next().is_some_and(|part| !part.is_empty()),
        // The two forms of a space link (ADDR-21). A carrier can escape the
        // colons of the second, in either case of the hexadecimal digit.
        link if ["cf%3A%2F%2F", "did:", "did%3A", "did%3a"]
            .iter()
            .any(|start| link.starts_with(start)) =>
        {
            true
        }
        "spaces" => !segments.any(|part| matches!(part, "api" | "ws" | "health")),
        "ws"
        | "health"
        | ".well-known"
        | "api"
        | "operator"
        | "auth"
        | "dev"
        | "plans"
        | "assets"
        | "build-manifest.json" => false,
        _ => {
            headers
                .get(header::ACCEPT)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.contains("text/html"))
                && !path.ends_with(".plan")
        }
    }
}

pub(crate) struct HttpState {
    builds: Mutex<Arc<Builds>>,
    peers: Mutex<BTreeMap<[u8; 32], std::sync::Weak<crate::directory::Peer>>>,
    pub(crate) routed_sessions: crate::resolve::RoutedSessions,
    lookups: Arc<LookupPool>,
    /// The principals for whom the server is downloading a picture.
    downloads: Arc<Mutex<BTreeSet<PrincipalId>>>,
    pub(crate) directory: crate::directory::Directory,
    compiler: Arc<CompilePool>,
    compile_slots: Arc<Semaphore>,
    compile_frame: usize,
    address: SocketAddr,
    static_dir: PathBuf,
    pub(crate) auth: Auth,
    pub(crate) connections: TaskTracker,
    pub(crate) stopping: CancellationToken,
}

/// Serves one signed directory until shutdown.
pub async fn serve_directory(
    listener: TcpListener,
    static_dir: PathBuf,
    mut auth: Auth,
    data: PathBuf,
    policy: crate::directory::CreationPolicy,
    compile: CompileConfig,
    shutdown: impl Future<Output = ()> + Send,
) -> HostResult<()> {
    let public = static_dir.canonicalize()?;
    fs::create_dir_all(&data)?;
    let data = data.canonicalize()?;
    if data.starts_with(&public) || public.starts_with(&data) {
        return Err("Space files must be private".into());
    }
    let gate = auth.interconnect.as_ref().map(|i| i.gate.clone());
    let remote = auth.remote_view.take();
    let directory = tokio::task::spawn_blocking(move || {
        use crate::directory::Directory;
        match (gate, remote) {
            (Some(gate), Some(remote)) => Directory::with_remote_view(&data, policy, gate, remote),
            (None, Some(_)) => Err("A remote view needs a directory with a gate".into()),
            (gate, None) => Directory::gated(&data, policy, gate),
        }
    })
    .await??;
    serve(listener, public, auth, directory, compile, shutdown).await
}

/// Starts accepting connections after all startup checks have succeeded.
pub async fn serve(
    mut listener: TcpListener,
    static_dir: PathBuf,
    mut auth: Auth,
    directory: crate::directory::Directory,
    compile: CompileConfig,
    shutdown: impl Future<Output = ()> + Send,
) -> HostResult<()> {
    let static_dir = static_dir.canonicalize()?;
    if !static_dir.is_dir() {
        return Err("Expected a public directory".into());
    }
    let deployment = &mut auth.deployment;
    if let Some(policy) = &mut deployment.config.delegations {
        directory.install_revocations(policy, &deployment.sessions)?;
    }
    if auth.dev_reload && !listener.local_addr()?.ip().is_loopback() {
        return Err("Development reload requires a loopback listener".into());
    }
    let builds = Builds::load(&static_dir, &auth.deployment.config, None)?;
    if !auth.dev_reload {
        auth.deployment.config.builds.clone_from(&builds.listed);
    }
    let interconnect = auth.interconnect.take();
    if let Some(interconnect) = &interconnect {
        if !directory.shared.answers_to(&interconnect.gate) {
            return Err("The directory must answer to the interconnect's gate".into());
        }
        interconnect.spaces.attach(&directory.shared);
    }
    let peer_source = auth.peer_source.take();
    if peer_source.is_some() && directory.shared.gate().is_none() {
        return Err("Peer streams need a directory with a gate".into());
    }
    let compile_frame = compile.max_frame_bytes;
    let slots = compile
        .workers
        .saturating_add(compile.queue_capacity)
        .min(Semaphore::MAX_PERMITS);
    let compiler = Arc::new(CompilePool::new(compile)?);
    let connections = TaskTracker::new();
    let stopping = CancellationToken::new();
    let state = Arc::new(HttpState {
        builds: Mutex::new(Arc::new(builds)),
        peers: Mutex::default(),
        routed_sessions: Default::default(),
        directory,
        compiler,
        compile_frame,
        compile_slots: Arc::new(Semaphore::new(slots)),
        lookups: Arc::new(lookup_pool()?),
        downloads: Arc::default(),
        address: listener.local_addr()?,
        static_dir,
        auth,
        connections: connections.clone(),
        stopping: stopping.clone(),
    });
    state.directory.shared.following.start(
        &state.directory.shared,
        state.auth.deployment.key.clone(),
        Arc::downgrade(&state.compiler),
    )?;
    let router = Router::new()
        .route(
            "/operator/wake-followers",
            axum::routing::post(wake_followers),
        )
        .route("/ws", get(websocket))
        .route("/api/upload", axum::routing::post(upload))
        .route("/api/upload/address", axum::routing::post(upload_address))
        .route("/api/fetch", axum::routing::post(fetch_file))
        .route(
            "/spaces/{space}/plans/{hash}/files/{*specifier}",
            get(crate::files::get),
        )
        .route(
            "/spaces/{space}/plans/{hash}/files/",
            get(crate::files::get),
        )
        .route("/spaces/{space}/plans/{hash}/files", get(crate::files::get))
        .route("/spaces/{space}/api/bootstrap", get(bootstrap))
        .route("/health", get(socket::alive))
        .route("/.well-known/cf-server", get(description))
        .route(
            "/api/composition-policy",
            get(|State(state): State<Arc<HttpState>>| async move {
                Json(state.directory.shared.policy.composition)
            }),
        )
        .route("/api/compile", get(compile_socket))
        .route(page_policy::GUEST_FRAME, get(page_policy::guest_frame))
        .route("/build-manifest.json", get(build_asset))
        .route("/assets/{*path}", get(build_asset))
        .fallback(build_asset)
        .layer(middleware::from_fn_with_state(state.clone(), cross_origin))
        .with_state(state.clone());
    eprintln!("Compiled-row server listening on {}", state.address);
    if let Some(interconnect) = interconnect {
        eprintln!(
            "Accepting routers on {}",
            interconnect.endpoint.local_addr()?
        );
        connections.spawn(accept_routers(state.clone(), interconnect));
    }
    if let Some(source) = peer_source {
        connections.spawn(crate::peer_protocol::serve(state.clone(), source));
    }
    let mut shutdown = pin!(shutdown);
    let mut http = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            Some(_) = http.join_next() => {},
            (stream, peer) = accept_stream(&mut listener) => {
                let router = router.clone().layer(Extension(ConnectInfo(peer)));
                http.spawn(serve_connection(stream, router, stopping.clone()));
            }
        }
    }
    drop(listener);
    drop(router);
    stopping.cancel();
    let drain_http = async {
        if timeout(HTTP_DRAIN_TIMEOUT, async {
            while http.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            http.shutdown().await;
        }
    };
    drain_http.await;
    connections.close();
    connections.wait().await;
    state.directory.shutdown().await;
    tokio::task::spawn_blocking(move || drop(state)).await?;
    Ok(())
}

/// Sends consecutive WebSocket frames without waiting for the first frame's ACK.
async fn accept_stream(listener: &mut TcpListener) -> (TcpStream, SocketAddr) {
    let (stream, peer) = Listener::accept(listener).await;
    let _ = stream.set_nodelay(true);
    (stream, peer)
}

#[tokio::test]
async fn accepted_streams_disable_nagle() {
    let mut listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (stream, _) = accept_stream(&mut listener).await;
    assert!(stream.nodelay().unwrap());
}

/// Tracks whether an HTTP/1.1 connection closed before reaching client EOF so
/// `serve_connection` can perform an RFC 9112 §9.6 lingering close instead of
/// dropping unread request bytes with a TCP RST.
struct LingerIo {
    stream: Option<TcpStream>,
    slot: Weak<Mutex<Option<TcpStream>>>,
    read_eof: bool,
    wrote_any: bool,
}

impl LingerIo {
    fn new(stream: TcpStream, slot: Weak<Mutex<Option<TcpStream>>>) -> Self {
        Self {
            stream: Some(stream),
            slot,
            read_eof: false,
            wrote_any: false,
        }
    }
}

impl Drop for LingerIo {
    fn drop(&mut self) {
        if self.wrote_any
            && !self.read_eof
            && let Some(slot) = self.slot.upgrade()
            && let Some(stream) = self.stream.take()
        {
            *slot.lock().expect("linger slot") = Some(stream);
        }
    }
}

impl AsyncRead for LingerIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let remaining = buf.remaining();
        let before = buf.filled().len();
        let result = Pin::new(this.stream.as_mut().expect("active stream")).poll_read(cx, buf);
        if remaining > 0 && matches!(result, Poll::Ready(Ok(()))) && buf.filled().len() == before {
            this.read_eof = true;
        }
        result
    }
}

impl AsyncWrite for LingerIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let result = Pin::new(this.stream.as_mut().expect("active stream")).poll_write(cx, buf);
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) {
            this.wrote_any = true;
        }
        result
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let result =
            Pin::new(this.stream.as_mut().expect("active stream")).poll_write_vectored(cx, bufs);
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) {
            this.wrote_any = true;
        }
        result
    }

    fn is_write_vectored(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(AsyncWrite::is_write_vectored)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.get_mut().stream.as_mut().expect("active stream")).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.get_mut().stream.as_mut().expect("active stream")).poll_shutdown(cx)
    }
}

/// Half-closes the write side and drains unread request bytes until peer EOF
/// or bounded limits so the kernel does not emit TCP RST while a reverse proxy
/// or client is still reading an early error response (RFC 9112 §9.6).
async fn linger_close(mut stream: TcpStream, stopping: &CancellationToken) {
    let _ = stream.shutdown().await;
    let deadline = Instant::now() + LINGER_TIMEOUT;
    let mut drained = 0usize;
    let mut scratch = [0u8; 8192];
    while drained < LINGER_MAX_BYTES {
        let cap = (LINGER_MAX_BYTES - drained).min(scratch.len());
        let step = deadline.min(Instant::now() + LINGER_IDLE_TIMEOUT);
        tokio::select! {
            biased;
            _ = stopping.cancelled() => break,
            read = timeout_at(step, stream.read(&mut scratch[..cap])) => match read {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                Ok(Ok(n)) => drained = drained.saturating_add(n),
            },
        }
    }
}

/// Bound on reading a routed stream's opening header so an authenticated
/// router or peer server cannot park tasks indefinitely on silent streams.
pub(crate) const ROUTED_HEADER_TIMEOUT: Duration = Duration::from_secs(10);

/// Accepts routers on the interconnect until shutdown, which closes every
/// connection and so ends their streams.
async fn accept_routers(state: Arc<HttpState>, interconnect: crate::interconnect::Interconnect) {
    let crate::interconnect::Interconnect {
        endpoint,
        gate,
        require_session_binding,
        ..
    } = interconnect;
    loop {
        let incoming = tokio::select! {
            _ = state.stopping.cancelled() => break,
            incoming = endpoint.accept() => match incoming {
                Some(incoming) => incoming,
                None => break,
            },
        };
        let connection = router_connection(
            state.clone(),
            gate.clone(),
            require_session_binding,
            incoming,
        );
        state.connections.spawn(connection);
    }
    endpoint.close(quinn::VarInt::from_u32(0), b"shutdown");
}

/// Serves each stream a router opens under a lease of its own.
async fn router_connection(
    state: Arc<HttpState>,
    gate: Arc<dyn crate::interconnect::InterconnectGate>,
    require_session_binding: bool,
    incoming: quinn::Incoming,
) {
    let Ok(connection) = incoming.await else {
        return;
    };
    let router = crate::interconnect::connected_router(&connection);
    while let Ok((mut send, mut recv)) = connection.accept_bi().await {
        let (state, gate, router) = (state.clone(), gate.clone(), router.clone());
        state.clone().connections.spawn(async move {
            let header = tokio::time::timeout(
                ROUTED_HEADER_TIMEOUT,
                crate::interconnect::StreamOpenHeader::read(&mut recv),
            )
            .await;
            match header {
                Ok(Ok(header)) => {
                    socket::routed(
                        state,
                        gate,
                        require_session_binding,
                        router,
                        header,
                        send,
                        recv,
                    )
                    .await
                }
                Ok(Err(_)) | Err(_) => {
                    let refused = quinn::VarInt::from_u32(crate::interconnect::REFUSED);
                    let _ = send.reset(refused);
                    let _ = recv.stop(refused);
                }
            }
        });
    }
}

/// Serves one HTTP connection with graceful shutdown until its task is aborted.
async fn serve_connection(stream: TcpStream, router: Router, stopping: CancellationToken) {
    let service = TowerToHyperService::new(router);
    let mut builder = http1::Builder::new();
    builder.timer(TokioTimer::new());
    let linger_slot = Arc::new(Mutex::new(None));
    let io = TokioIo::new(LingerIo::new(stream, Arc::downgrade(&linger_slot)));
    let result = {
        let mut connection = pin!(builder.serve_connection(io, service).with_upgrades());
        tokio::select! {
            res = &mut connection => res,
            _ = stopping.cancelled() => {
                connection.as_mut().graceful_shutdown();
                connection.await
            }
        }
    };
    let stream = linger_slot.lock().expect("linger slot").take();
    if result.is_ok()
        && !stopping.is_cancelled()
        && let Some(stream) = stream
    {
        linger_close(stream, &stopping).await;
    }
}

#[tokio::test]
async fn early_reject_lingers_instead_of_resetting_streaming_upload() {
    let router = Router::new()
        .route(
            "/forbid",
            axum::routing::post(|| async { StatusCode::FORBIDDEN }),
        )
        .route(
            "/too-large",
            axum::routing::post(|request: Request| async move {
                match axum::body::to_bytes(request.into_body(), 16).await {
                    Ok(_) => StatusCode::OK,
                    Err(_) => StatusCode::PAYLOAD_TOO_LARGE,
                }
            }),
        );
    let mut listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stopping = CancellationToken::new();
    let server_stop = stopping.clone();
    let server_router = router.clone();
    let server = tokio::spawn(async move {
        let mut tasks = JoinSet::new();
        loop {
            tokio::select! {
                _ = server_stop.cancelled() => break,
                (stream, _) = accept_stream(&mut listener) => {
                    tasks.spawn(serve_connection(stream, server_router.clone(), server_stop.clone()));
                }
            }
        }
        while tasks.join_next().await.is_some() {}
    });

    let payload = vec![b'a'; 1024 * 1024];
    for (path, expected) in [
        ("/forbid", "HTTP/1.1 403 "),
        ("/too-large", "HTTP/1.1 413 "),
    ] {
        // Synchronous client writing a 1 MiB body before reading the response.
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let headers = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nContent-Type: image/jpeg\r\n\r\n",
            payload.len()
        );
        stream.write_all(headers.as_bytes()).await.unwrap();
        stream.write_all(&payload).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let head = String::from_utf8_lossy(&response);
        assert!(
            head.starts_with(expected),
            "{path} sync client got: {head:?}"
        );

        // Concurrent proxy-style client streaming chunks while reading the reply.
        let stream = TcpStream::connect(addr).await.unwrap();
        let (mut reader, mut writer) = stream.into_split();
        let write_headers = headers.into_bytes();
        let write_payload = payload.clone();
        let write_task = tokio::spawn(async move {
            writer.write_all(&write_headers).await?;
            for chunk in write_payload.chunks(16 * 1024) {
                if writer.write_all(chunk).await.is_err() {
                    break;
                }
            }
            io::Result::Ok(())
        });
        let mut response = Vec::new();
        reader.read_to_end(&mut response).await.unwrap();
        let _ = write_task.await;
        let head = String::from_utf8_lossy(&response);
        assert!(
            head.starts_with(expected),
            "{path} concurrent client got: {head:?}"
        );
    }

    stopping.cancel();
    server.await.unwrap();
}

type Lookup = Box<dyn FnOnce() + Send>;

/// Cursor recovery can block on storage. A fixed number of workers bounds
/// native threads independently of the number of spaces waking together.
pub(crate) struct LookupPool {
    send: Option<tokio::sync::mpsc::Sender<Lookup>>,
    queue: Arc<Mutex<LookupQueue>>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

// Keep requests in FIFO order, but wake the most recently idle worker.
// Rotating a serial workload through the pool spreads its working set
// across every allocator arena.
struct LookupQueue {
    receive: tokio::sync::mpsc::Receiver<Lookup>,
    idle: Vec<std::sync::mpsc::SyncSender<()>>,
}

impl Drop for LookupPool {
    fn drop(&mut self) {
        self.send.take();
        for worker in self.queue.lock().expect("lookup queue").idle.drain(..) {
            let _ = worker.try_send(());
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

pub(crate) fn lookup_pool() -> HostResult<LookupPool> {
    let count = crate::launch::directory_workers()?;
    let (send, receive) = tokio::sync::mpsc::channel::<Lookup>(count.saturating_mul(4).max(32));
    let mut pool = LookupPool {
        send: Some(send),
        queue: Arc::new(Mutex::new(LookupQueue {
            receive,
            idle: Vec::with_capacity(count),
        })),
        workers: Vec::with_capacity(count),
    };
    for _ in 0..count {
        let queue = pool.queue.clone();
        let runtime = tokio::runtime::Handle::current();
        pool.workers.push(
            std::thread::Builder::new()
                .name("row-directory".into())
                .stack_size(crate::launch::EVALUATION_STACK_BYTES)
                .spawn(move || {
                    use tokio::sync::mpsc::error::TryRecvError;
                    let _guard = runtime.enter();
                    let (wake, wait) = std::sync::mpsc::sync_channel(1);
                    loop {
                        let mut jobs = queue.lock().expect("lookup queue");
                        match jobs.receive.try_recv() {
                            Ok(run) => {
                                drop(jobs);
                                // A panic drops the reply. Keep serving other spaces.
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
                            }
                            Err(TryRecvError::Empty) => {
                                // Register under the same lock the sender takes
                                // after enqueueing so a wake cannot be lost.
                                jobs.idle.push(wake.clone());
                                drop(jobs);
                                if wait.recv().is_err() {
                                    break;
                                }
                            }
                            Err(TryRecvError::Disconnected) => break,
                        }
                    }
                })?,
        );
    }
    Ok(pool)
}

#[tokio::test]
async fn lookup_pool_respects_directory_workers() {
    // Each child gets its own environment without racing other server tests.
    const CASE: &str = "CF_TEST_LOOKUP_WORKERS";
    if let Ok(value) = std::env::var(CASE) {
        let pool = lookup_pool();
        if let Ok(count @ 1..=128) = value.parse::<usize>() {
            let pool = pool.unwrap();
            assert_eq!(pool.workers.len(), count);
            assert_eq!(
                pool.send.as_ref().unwrap().max_capacity(),
                (count * 4).max(32)
            );
            let dir = tempfile::tempdir().unwrap();
            let directory =
                crate::directory::Directory::open(dir.path(), Default::default()).unwrap();
            assert_eq!(directory.delivery_permits(), count);
        } else {
            assert!(pool.is_err());
        }
        return;
    }
    for value in ["64", "2", "0", "129", "invalid"] {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "http::lookup_pool_respects_directory_workers"])
            .env("CF_DIRECTORY_WORKERS", value)
            .env(CASE, value)
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && output.contains("1 passed"),
            "{value}: {output}"
        );
    }
}

impl HttpState {
    pub(crate) async fn lookup<T: Send + 'static>(
        &self,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> HostResult<T> {
        self.lookups.lookup(run).await
    }
}

impl LookupPool {
    pub(crate) async fn lookup<T: Send + 'static>(
        &self,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> HostResult<T> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.send
            .as_ref()
            .ok_or("Directory stopped")?
            .send(Box::new(move || {
                let _ = reply.send(run());
            }))
            .await
            .map_err(|_| "Directory stopped")?;
        if let Some(worker) = self.queue.lock().expect("lookup queue").idle.pop() {
            let _ = worker.try_send(());
        }
        Ok(result.await?)
    }
}

/// Returns whether a client can mount this template as a top-level presentation.
pub(crate) fn presentation(plan: &ExecutablePlan, view: ViewId) -> bool {
    plan.interface.presentations.contains_key(&view) || root_view(plan) == Some(view)
}

/// Selects the implicit web mount. Explicit addresses still select their own roots.
pub(crate) fn web_view(plan: &ExecutablePlan) -> Option<ViewId> {
    plan.interface
        .web_presentation()
        .or_else(|| root_view(plan))
}

/// A list mounts its item view inside the entry UI. Region arms can
/// contain lists at any depth and inherit the containing view.
pub(crate) fn root_view(plan: &ExecutablePlan) -> Option<ViewId> {
    if let Some((&id, _)) = plan.interface.outputs.iter().find(|(id, output)| {
        output.name.current.index_key() == b"[UI]"
            && plan.views.get(id).is_some_and(|v| v.template.is_some())
    }) {
        return Some(id);
    }
    let mut nested = BTreeSet::new();
    let mut children = BTreeSet::new();
    let mut nodes: Vec<_> = plan.templates.values().map(|t| (t.view, &t.root)).collect();
    while let Some((owner, node)) = nodes.pop() {
        match node {
            TemplateNode::List { view, item, .. } => {
                // A view may list its own rows with a separate item template.
                if *view != owner {
                    nested.insert(*view);
                }
                children.insert(*item);
            }
            TemplateNode::Region { arms, default, .. } => {
                children.extend(arms.values().chain(default))
            }
            TemplateNode::Element { children, .. }
            | TemplateNode::Fragment { children }
            | TemplateNode::Component { children, .. } => {
                nodes.extend(children.iter().map(|child| (owner, child)))
            }
            _ => {}
        }
    }
    let mut roots = plan.views.iter().filter_map(|(&id, view)| {
        (!plan.interface.presentations.contains_key(&id)
            && plan.interface.delegate_mount != Some(id)
            && plan.web_member_template(id).is_none()
            && !nested.contains(&id)
            && !children.contains(&view.template?))
        .then_some(id)
    });
    let root = roots.next()?;
    roots.next().is_none().then_some(root)
}

fn check_socket(headers: &HeaderMap) -> Result<(), StatusCode> {
    let has_protocol = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(','))
        .any(|protocol| protocol.trim() == PROTOCOL);
    if !has_protocol {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

/// One signed challenge and one binary compiler request per socket. This
/// route has no space lookup, so even a parked space stays parked.
async fn compile_socket(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    upgrade: RawUpgrade,
) -> Response {
    if let Err(status) = check_socket(&headers) {
        return status.into_response();
    }
    let Ok(slot) = state.compile_slots.clone().try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
        )
            .into_response();
    };
    let Some(authority) = socket::own_authority(&state, &headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let tracked = state.connections.token();
    let limit = state
        .compile_frame
        .max(commonfabric_core_identity::MIN_FOUR_DELEGATION_OPEN_BYTES);
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(limit)
        .max_frame_size(limit)
        .on_upgrade(move |socket| async move {
            let _tracked = tracked;
            let state = state;
            tokio::select! {
                _ = state.stopping.cancelled() => {},
                _ = compile_once(&state, socket, authority, slot) => {},
            }
        })
}

async fn compile_once(
    state: &HttpState,
    socket: RawSocket,
    authority: String,
    slot: tokio::sync::OwnedSemaphorePermit,
) {
    let mut socket = socket;
    let (lease, (session, _, _), welcome, _) = match socket::handshake(
        &state.auth,
        &authority,
        &mut socket,
        &mut Default::default(),
    )
    .await
    {
        Ok(value) => value,
        Err(refusal) => {
            let _ = socket::send(&mut socket, *refusal).await;
            return;
        }
    };
    if !matches!(
        timeout(WRITE_DEADLINE, socket::send(&mut socket, welcome)).await,
        Ok(Some(()))
    ) {
        return;
    }
    let principal = session.principal;
    let Ok(Some(Ok(Message::Binary(frame)))) = timeout(WRITE_DEADLINE, socket.recv()).await else {
        return;
    };
    // Keep the permit through decode even if the transport shuts down.
    let compiler = state.compiler.clone();
    let pending = tokio::task::spawn_blocking(move || {
        let reply = compiler.submit(principal, &frame);
        (slot, reply)
    })
    .await;
    let Ok((_slot, reply)) = pending else { return };
    let result = match reply {
        Ok(rx) => rx.await.unwrap_or(Err(CompileError::CompilerFailed)),
        Err(error) => Err(error),
    };
    if lease.live().is_err() {
        return;
    }
    let message = match result {
        Ok(bytes) => Message::Binary(bytes.into()),
        Err(error) => Message::Text(serde_json::to_string(&error).expect("compile error").into()),
    };
    let _ = timeout(WRITE_DEADLINE, socket.send(message)).await;
}

type WebSocket = RawSocket;

fn supports_delivery(core: &CoreSupport, bytes: &[u8]) -> bool {
    use crate::protocol::ServerMessage;
    use commonfabric_core_ir::plan::decode_hashed_executable;
    // A frame begins with its sequence and plan blob. Avoid decoding row
    // payloads on the steady-state path with an empty dictionary.
    if bytes.get(5) == Some(&5)
        && matches!(
            bytes.get(18..),
            Some([0, 0, 0, 0, ..] | [4, 0, 0, 0, 0, 0, 0, 0, ..])
        )
    {
        return true;
    }
    let plans = match ServerMessage::decode(bytes) {
        Ok(ServerMessage::First(first)) => first.dictionaries.plans,
        Ok(ServerMessage::Frame(frame)) => frame.dictionaries.plans,
        _ => return false,
    };
    check_plans(&plans, |hash, payload| {
        decode_hashed_executable(payload).is_ok_and(|(plan, actual)| {
            actual == hash
                && core.formats.contains(&plan.header.format_version)
                && core.profiles.contains(&plan.header.execution_profile.0)
        })
    })
}

/// Visits each plan in a delivery dictionary, rejecting malformed tables.
pub(crate) fn check_plans(
    mut table: &[u8],
    mut check: impl FnMut(PlanHash, &[u8]) -> bool,
) -> bool {
    fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
        let (field, rest) = bytes.split_first_chunk::<N>()?;
        *bytes = rest;
        Some(*field)
    }

    if table.is_empty() {
        return true;
    }
    let Some(count) = take(&mut table) else {
        return false;
    };
    for _ in 0..u32::from_le_bytes(count) {
        let (Some(hash), Some(len)) = (take::<32>(&mut table), take::<4>(&mut table)) else {
            return false;
        };
        let Some((payload, rest)) = table.split_at_checked(u32::from_le_bytes(len) as usize) else {
            return false;
        };
        if !check(PlanHash(hash), payload) {
            return false;
        }
        table = rest;
    }
    table.is_empty()
}

async fn websocket(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    upgrade: RawUpgrade,
) -> Response {
    if let Err(status) = check_socket(&headers) {
        return status.into_response();
    }
    socket::upgrade(state, headers, upgrade)
}

pub(crate) fn session_peer(
    state: &HttpState,
    headers: &HeaderMap,
) -> Option<Arc<crate::directory::Peer>> {
    let token = crate::auth::decode_hex(
        headers
            .get(header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?,
    )?;
    state.peers.lock().ok()?.get(&token)?.upgrade()
}

/// The turn of a space that can serve a request, which one that the gate
/// refuses or that is fenced cannot yet.
async fn open_turn(
    directory: &crate::directory::Shared,
    space: [u8; 32],
) -> Option<crate::directory::Turn> {
    let turn = directory.turn(space).await.ok()?;
    (!directory.fenced(space)).then_some(turn)
}

/// The answer for a space whose turn gave nothing: `otherwise`, unless the
/// space could not open.
fn without_space(
    directory: &crate::directory::Shared,
    space: [u8; 32],
    otherwise: StatusCode,
) -> Response {
    if directory.fenced(space) {
        unavailable()
    } else {
        otherwise.into_response()
    }
}

/// Tells an HTTP client to repeat its request.
fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::RETRY_AFTER, "1"),
            (header::CACHE_CONTROL, "no-store"),
        ],
    )
        .into_response()
}

async fn upload(State(state): State<Arc<HttpState>>, request: Request) -> Response {
    let headers = request.headers();
    let Some(peer) = session_peer(&state, headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(space) = headers
        .get("x-cf-space")
        .and_then(|v| v.to_str().ok())
        .and_then(crate::auth::decode_hex)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(media) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|v| valid_media(v))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let media = media.to_owned();
    let directory = state.directory.shared.clone();
    let limit = directory.policy.max_file_bytes;
    if limit == 0 {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), limit).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    store_upload(&state, peer, space, media, bytes, false).await
}

fn upload_fault(
    directory: &crate::directory::Shared,
    space: [u8; 32],
    error: Box<dyn std::error::Error + Send + Sync>,
) -> Response {
    if error.is::<crate::interconnect::GateRefusal>() || crate::directory::retryable_wake(&*error) {
        return unavailable();
    }
    eprintln!("Could not store an upload: {error}");
    without_space(directory, space, StatusCode::INTERNAL_SERVER_ERROR)
}

/// Stores one file and answers with the receipt that an event needs.
async fn store_upload(
    state: &HttpState,
    peer: Arc<crate::directory::Peer>,
    space: [u8; 32],
    media: String,
    bytes: Bytes,
    from_address: bool,
) -> Response {
    let directory = state.directory.shared.clone();
    let Some(turn) = open_turn(&directory, space).await else {
        return unavailable();
    };
    let host = directory.clone();
    match state
        .lookup(move || host.upload(turn, &peer, media, &bytes, from_address))
        .await
    {
        Ok(Ok(Some(Ok(result)))) => {
            ([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response()
        }
        Ok(Ok(Some(Err(())))) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Ok(Ok(None)) => without_space(&directory, space, StatusCode::FORBIDDEN),
        Ok(Err(error)) | Err(error) => upload_fault(&directory, space, error),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AddressRequest {
    address: String,
}

/// Holds the one download that a principal may have at a time.
struct DownloadSlot {
    downloads: Arc<Mutex<BTreeSet<PrincipalId>>>,
    principal: PrincipalId,
}

impl DownloadSlot {
    fn take(downloads: &Arc<Mutex<BTreeSet<PrincipalId>>>, principal: PrincipalId) -> Option<Self> {
        let mut running = downloads.lock().ok()?;
        // A slot that is dropped takes the lock, so make one only if it is free.
        (running.len() < MAX_DOWNLOADS && running.insert(principal)).then(|| Self {
            downloads: downloads.clone(),
            principal,
        })
    }
}

impl Drop for DownloadSlot {
    fn drop(&mut self) {
        if let Ok(mut running) = self.downloads.lock() {
            running.remove(&self.principal);
        }
    }
}

#[test]
fn a_download_slot_is_free_again_when_it_is_dropped() {
    let downloads = Arc::default();
    let take = |id| DownloadSlot::take(&downloads, PrincipalId([id; 32]));
    let mut slots: Vec<_> = (0..MAX_DOWNLOADS as u8).map(take).collect();
    assert!(slots.iter().all(Option::is_some));
    assert!(take(99).is_none());
    slots.pop();
    assert!(take(0).is_none());
    assert!(take(99).is_some());
}

/// Downloads a picture from an address that a person or their agent gave, and
/// stores it as a file of that person whose label says that it is from the web
/// (EFFECT-76, LABEL-105). The address reaches no event, label or log. An
/// agent's tool checks the address for what the agent has read, not the server.
async fn upload_address(State(state): State<Arc<HttpState>>, request: Request) -> Response {
    let headers = request.headers();
    let Some(peer) = session_peer(&state, headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(space) = headers
        .get("x-cf-space")
        .and_then(|v| v.to_str().ok())
        .and_then(crate::auth::decode_hex)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(body) = axum::body::to_bytes(request.into_body(), MAX_ADDRESS_BYTES).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(AddressRequest { address }) = serde_json::from_slice(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let directory = state.directory.shared.clone();
    let limit = directory.policy.max_file_bytes;
    if limit == 0 {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(turn) = open_turn(&directory, space).await else {
        return unavailable();
    };
    let checked = {
        let (directory, peer) = (directory.clone(), peer.clone());
        state
            .lookup(move || directory.may_download(turn, &peer))
            .await
    };
    match checked {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return without_space(&directory, space, StatusCode::FORBIDDEN),
        Ok(Err(error)) | Err(error) => return upload_fault(&directory, space, error),
    }
    let Some(slot) = DownloadSlot::take(&state.downloads, peer.session.principal) else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let network = directory.policy.network.as_deref();
    let network = network.unwrap_or(&commonfabric_core_fetch::Internet);
    let picture = commonfabric_core_fetch::picture(network, &address, limit, Arc::new(slot));
    let picture = tokio::select! {
        () = peer.closed.cancelled() => return StatusCode::UNAUTHORIZED.into_response(),
        () = state.stopping.cancelled() => return unavailable(),
        picture = timeout(DOWNLOAD_TIMEOUT, picture) => picture,
    };
    use commonfabric_core_fetch::Error;
    match picture {
        Ok(Ok(picture)) => {
            let media = picture.media.to_owned();
            store_upload(&state, peer, space, media, picture.bytes.into(), true).await
        }
        Ok(Err(Error::Size)) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Ok(Err(Error::Type)) => StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response(),
        // The reply does not tell a private address from one that is down.
        _ => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
    }
}

fn valid_media(value: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    value.len() <= 255
        && value
            .split_once('/')
            .is_some_and(|(kind, sub)| token(kind) && token(sub))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRequest {
    space: String,
    instance: String,
    view: u32,
    row: String,
    column: u32,
    #[serde(default)]
    path: Vec<u32>,
}

async fn fetch_file(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    file_response(&state, &headers, &body)
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn file_response(state: &HttpState, headers: &HeaderMap, body: &[u8]) -> Option<Response> {
    let peer = session_peer(state, headers)?;
    let request: FileRequest = serde_json::from_slice(body).ok()?;
    let decode = crate::auth::decode_hex::<32>;
    let at = Location {
        instance: decode(&request.instance)?,
        row: decode(&request.row)?,
        view: request.view,
        column: request.column,
        path: request.path,
    };
    let space = decode(&request.space)?;
    let directory = &state.directory.shared;
    let read = directory.read_file(&state.lookups, space, peer.clone(), at);
    let (media, bytes) = match read.await? {
        Ok(file) => file,
        Err(()) => return Some(unavailable()),
    };
    let size = bytes.len();
    let mut reply = if let Some(header) = headers.get(header::RANGE) {
        let Some((start, end)) = byte_range(header.to_str().ok()?, size) else {
            return Some(
                (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [(header::CONTENT_RANGE, format!("bytes */{size}"))],
                )
                    .into_response(),
            );
        };
        (
            StatusCode::PARTIAL_CONTENT,
            [(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))],
            Bytes::from(bytes).slice(start..=end),
        )
            .into_response()
    } else {
        bytes.into_response()
    };
    let h = reply.headers_mut();
    h.insert(header::CONTENT_TYPE, media.parse().ok()?);
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().ok()?);
    h.insert(header::ACCEPT_RANGES, "bytes".parse().ok()?);
    h.insert(header::CACHE_CONTROL, "private, no-store".parse().ok()?);
    h.insert(header::CONTENT_DISPOSITION, "attachment".parse().ok()?);
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        "sandbox; default-src 'none'".parse().ok()?,
    );
    Some(reply)
}

fn byte_range(header: &str, size: usize) -> Option<(usize, usize)> {
    let (left, right) = header.strip_prefix("bytes=")?.split_once('-')?;
    let last = size.checked_sub(1)?;
    let start = if left.is_empty() {
        size.saturating_sub(right.parse().ok()?)
    } else {
        left.parse().ok()?
    };
    let end = if left.is_empty() || right.is_empty() {
        last
    } else {
        last.min(right.parse().ok()?)
    };
    (start <= end).then_some((start, end))
}

/// A root lookup requires both a live socket and a space ID. Reuse the
/// socket's access, scope and instance label checks under the writer turn.
async fn bootstrap(
    State(state): State<Arc<HttpState>>,
    Path(space): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(peer) = session_peer(&state, &headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(id) = crate::auth::decode_hex(&space) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let directory = state.directory.shared.clone();
    let Some(turn) = open_turn(&directory, id).await else {
        return unavailable();
    };
    let host = directory.clone();
    match state.lookup(move || host.bootstrap(turn, &peer)).await {
        Ok(Some(body)) => ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        _ => without_space(&directory, id, StatusCode::NOT_FOUND),
    }
}

/// An operator can occasion checks only on the deployment it signed for.
/// The reply is `committed` only if every follower runs the newest release
/// that its follow installs, and it counts the followers in each state.
async fn wake_followers(State(state): State<Arc<HttpState>>, body: Bytes) -> Response {
    match state.directory.shared.wake_publication(&body).await {
        Ok(Some(woken)) => Json(serde_json::json!({
            "status": if woken.complete() { "committed" } else { "incomplete" },
            "woken": woken.spaces,
            "states": woken.states,
        }))
        .into_response(),
        Ok(None) => StatusCode::FORBIDDEN.into_response(),
        Err(error) => {
            crate::auth::log_error("Follower wake failed", error);
            unavailable()
        }
    }
}

/// Publishes immutable files first. The retention index belongs to the
/// deployment, so a binary upgrade never replaces it with build-machine state.
#[cfg(feature = "embed-assets")]
pub(crate) fn publish_embedded(dir: &std::path::Path) -> HostResult<()> {
    use std::io::Write;
    let publish = |path: &std::path::Path, bytes: &[u8]| -> HostResult<()> {
        let parent = path.parent().ok_or("Missing asset parent")?;
        fs::create_dir_all(parent)?;
        if parent.canonicalize()? != parent {
            return Err("Invalid asset directory".into());
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    };
    macro_rules! embed {
        ($($name:literal),+) => {
            $(
                let bytes = include_bytes!(concat!("../../target/row-assets/", $name));
                publish(&dir.join("assets").join(digest(bytes)).join($name), bytes)?;
                publish(&dir.join($name), bytes)?;
            )+
        }
    }
    embed!(
        "commonfabric_core_wasm.wasm",
        "index.html",
        "main.js",
        "map.js",
        "worker.js",
        "build-manifest.json"
    );
    Ok(())
}
