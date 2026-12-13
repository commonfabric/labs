//! HTTP asset delivery and the authenticated binary session endpoint.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    future::Future,
    net::SocketAddr,
    path::PathBuf,
    pin::pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Extension, Json, Router,
    body::{Body, Bytes},
    extract::{
        ConnectInfo, Path, Request, State, WebSocketUpgrade as RawUpgrade,
        ws::{Message, WebSocket as RawSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
    serve::Listener,
};
use commonfabric_core_abi::{
    session::{ClientKind, Closing, Control, CoreSupport},
    source::{SaveResult, SourceMessage, SourceResult},
};
use commonfabric_core_exec::roles::{Role, SpaceRoles, role};
use commonfabric_core_ir::plan::{
    ExecutablePlan, PlanHash, SubPlanTarget, TemplateNode, ViewId, decode_executable, decode_plan,
    encode_executable, executable_hash,
};
use commonfabric_core_store::binding::Store;
use commonfabric_core_verify::InstalledPlan;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::Serialize;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc},
    task::JoinSet,
    time::{timeout, timeout_at},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tower_http::services::ServeFile;

use crate::{
    HostResult,
    auth::{Auth, Challenge, PROTOCOL, hex},
    compile::{CompileConfig, CompileError, CompilePool},
    config::MultiConfig,
    directory::SpaceId,
    protocol::{ClientMessage, DecodeError, MAX_FRAME_BYTES},
    queue::{Queue, Space},
    runtime::{
        SpaceRuntime,
        browser::{Browser, Catalog, Endpoint, Root},
    },
    session::{Outbound, Session},
    source::{NativeEmitter, PatternCommand, PatternService, SaveError, decode_bundle, wire},
};

#[path = "session/socket.rs"]
pub(crate) mod socket;

const WRITE_DEADLINE: Duration = Duration::from_secs(10);
const HTTP_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

type StoreRead = Box<dyn FnOnce(&Store) + Send>;

/// Verified plan files supplied by the operator for HTTP delivery.
#[derive(Default)]
pub struct PlanAssets {
    pub(crate) entries: BTreeMap<PlanHash, PlanAsset>,
    order: Vec<PlanHash>,
    libraries: BTreeSet<PlanHash>,
    registered: BTreeSet<PlanHash>,
    generation_only: bool,
    store_read: Mutex<Option<StoreRead>>,
}

pub(crate) struct PlanAsset {
    bytes: Bytes,
    root_view: Option<ViewId>,
    pub(crate) installed: InstalledPlan,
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

impl PlanAssets {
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

    pub(crate) fn catalog(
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
            pending.insert(hash, (bytes, executable));
        }
        Self::verify(assets, pending)
    }

    fn verify(
        mut assets: Self,
        mut pending: BTreeMap<PlanHash, (Vec<u8>, ExecutablePlan)>,
    ) -> HostResult<Self> {
        while !pending.is_empty() {
            let ready = pending
                .iter()
                .find(|(_, (_, executable))| {
                    executable.sub_plans.values().all(|sub| match sub.target {
                        SubPlanTarget::Plan { hash } => assets.entries.contains_key(&hash),
                        SubPlanTarget::Reference { .. } => true,
                    })
                })
                .map(|(&hash, _)| hash)
                .ok_or("An installed plan has an unresolved import")?;
            let (bytes, executable) = pending.remove(&ready).expect("ready plan exists");
            let mut imports: Vec<_> = executable
                .sub_plans
                .values()
                .filter_map(|sub| match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => None,
                })
                .collect();
            imports.sort_unstable();
            imports.dedup();
            let imports: Vec<_> = imports
                .iter()
                .map(|hash| &assets.entries[hash].installed)
                .collect();
            let installed = InstalledPlan::install_with_imports(
                &encode_executable(&executable)?,
                ready,
                &imports,
            )?;
            assets.order.push(ready);
            assets.entries.insert(
                ready,
                PlanAsset {
                    bytes: Bytes::from(bytes),
                    root_view: root_view(&executable),
                    installed,
                },
            );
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
        let mut next = Self::default();
        let mut pending = BTreeMap::new();
        let mut stack = Vec::new();
        for (&hash, _) in self.installed_plans() {
            let version = *replacements.get(&hash).unwrap_or(&hash);
            if self.registered.contains(&hash) {
                next.registered.insert(version);
                next.libraries.insert(version);
            }
            stack.push(version);
        }
        let mut reader = store.reader()?;
        while let Some(hash) = stack.pop() {
            if pending.contains_key(&hash) {
                continue;
            }
            let bytes = match self.entries.get(&hash) {
                Some(asset) => asset.bytes.to_vec(),
                None => reader
                    .read(|s| s.plan_bytes(hash))?
                    .ok_or("Missing installed plan")?,
            };
            let plan = match decode_plan(&bytes) {
                Ok(plan) => plan.executable,
                Err(_) => decode_executable(&bytes)?,
            };
            if executable_hash(&plan)? != hash {
                return Err("Installed plan hash mismatch".into());
            }
            for sub in plan.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target {
                    stack.push(hash);
                }
            }
            pending.insert(hash, (bytes, plan));
        }
        Ok(Arc::new(Self::verify(next, pending)?))
    }

    pub(crate) fn bootstrap(self: &Arc<Self>, store: &Store) -> HostResult<Vec<serde_json::Value>> {
        if let Some(read) = self
            .store_read
            .lock()
            .map_err(|_| "Space read fault")?
            .take()
        {
            read(store);
            return Ok(Vec::new());
        }
        if self.generation_only {
            let generation = store
                .reader()?
                .read(|s| Ok(s.image_positions()?.generation))?;
            return Ok(vec![generation.into()]);
        }
        let current = self.current(store)?;
        let mut instances = Vec::new();
        for (_, asset) in current.roots() {
            let Some(view) = asset.root_view else {
                continue;
            };
            let lineage = asset.installed.verified().header.lineage;
            let row = crate::exec_core::install::configured(store, lineage)?
                .ok_or("Missing root instance")?;
            instances.push(serde_json::json!({
                "instanceId": hex(row.id.as_bytes()),
                "planHash": hex(&row.plan.0),
                "rootViewId": view.0
            }));
        }
        Ok(instances)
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

    pub(crate) fn roots(&self) -> impl Iterator<Item = (&PlanHash, &PlanAsset)> {
        self.entries
            .iter()
            .filter(|(id, _)| !self.libraries.contains(id))
    }

    pub(crate) fn root(&self, id: PlanHash) -> Option<&PlanAsset> {
        self.entries
            .get(&id)
            .filter(|_| !self.libraries.contains(&id))
    }

    /// Only an explicitly registered library with its own lineage gets
    /// independent durable state and exported event targets.
    pub(crate) fn installed_plan(&self, hash: PlanHash) -> Option<&PlanAsset> {
        self.entries
            .get(&hash)
            .filter(|_| !self.libraries.contains(&hash) || self.registered.contains(&hash))
    }

    pub(crate) fn installed_plans(&self) -> impl Iterator<Item = (&PlanHash, &PlanAsset)> {
        self.order
            .iter()
            .filter_map(|hash| self.installed_plan(*hash).map(|asset| (hash, asset)))
    }

    /// Resolves the plans a client without a cache would receive (LABEL-96).
    pub(crate) fn delivery_hashes(
        &self,
        roots: impl IntoIterator<Item = PlanHash>,
    ) -> HostResult<BTreeSet<PlanHash>> {
        let mut pending = roots.into_iter().collect::<Vec<_>>();
        let mut seen = BTreeSet::new();
        while let Some(hash) = pending.pop() {
            if !seen.insert(hash) {
                continue;
            }
            let asset = self.entries.get(&hash).ok_or("Unknown plan dependency")?;
            for sub in asset.installed.verified().executable().sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target {
                    pending.push(hash);
                }
            }
        }
        Ok(seen)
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
        for (_, asset) in self.installed_plans() {
            store.install_plan(asset.installed.verified().executable())?;
        }
        Ok(())
    }
}

/// HTTP settings for one running space.
pub struct HttpConfig {
    pub static_dir: PathBuf,
    pub plans: Arc<PlanAssets>,
    pub auth: Auth,
}

enum Routes {
    Directory(Arc<Mutex<crate::directory::Directory>>),
    Single(Endpoint),
    Multi {
        pool: Arc<SpaceRuntime<Browser>>,
        plans: Arc<Catalog>,
    },
}

#[derive(Clone)]
struct SourceSession {
    queue: Arc<Queue>,
    session: Arc<Session>,
}

type SourceKey = ([u8; 32], Vec<u8>);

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

const BUILD_FILES: [(&str, &str); 4] = [
    ("commonfabric_core_wasm.wasm", "application/wasm"),
    ("index.html", "text/html;charset=utf-8"),
    ("main.js", "text/javascript"),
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
    files: BTreeMap<String, (&'static str, Bytes)>,
    current: Option<Bytes>,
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
            || manifest.files.len() != BUILD_FILES.len()
        {
            return Err("Invalid build manifest".into());
        }
        for (file, (name, media)) in manifest.files.into_iter().zip(BUILD_FILES) {
            if file.name != name
                || file.content_type != media
                || file.length == 0
                || crate::auth::decode_hex::<32>(&file.sha256).is_none()
                || file.path != format!("/assets/{}/{name}", file.sha256)
            {
                return Err("Invalid build file".into());
            }
            let data = match self.files.entry(file.path.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let data = asset_bytes(dir, &file.path)?;
                    if digest(&data) != file.sha256 {
                        return Err("Build file digest mismatch".into());
                    }
                    entry.insert((media, data))
                }
            };
            if data.1.len() != file.length {
                return Err("Build file length mismatch".into());
            }
        }
        self.files.insert(path.into(), ("application/json", bytes));
        Ok(crate::lifecycle::Build {
            identifier: manifest.identifier,
            formats: manifest.formats,
            profiles: manifest.profiles,
            manifest: path.into(),
        })
    }

    /// Publishes the current build first. Explicit registrations follow in
    /// operator order. Retired manifests stay pinned across process restarts.
    fn load(dir: &std::path::Path, auth: &mut Auth) -> HostResult<Self> {
        let mut builds = Self::default();
        let mut paths = Vec::new();
        if dir.join("build-manifest.json").try_exists()? {
            let bytes = asset_bytes(dir, "/build-manifest.json")?;
            paths.push(manifest_path(&digest(&bytes)));
            builds.current = Some(bytes);
        }
        let Some(deployment) = &mut auth.deployment else {
            for path in paths {
                builds.register(dir, &path)?;
            }
            return Ok(builds);
        };
        let config = &mut deployment.config;
        for build in &config.builds {
            if !paths.contains(&build.manifest) {
                paths.push(build.manifest.clone());
            }
        }
        let index = dir.join("assets/retained.json");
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
        let listed = paths
            .iter()
            .map(|path| builds.register(dir, path))
            .collect::<HostResult<Vec<_>>>()?;
        if changed {
            let file = tempfile::NamedTempFile::new_in(dir.join("assets"))?;
            serde_json::to_writer(file.as_file(), &retained)?;
            file.as_file().sync_all()?;
            file.persist(index)?;
        }
        config.builds = listed;
        Ok(builds)
    }
}

async fn build_asset(State(state): State<Arc<HttpState>>, request: Request) -> Response {
    let path = request.uri().path();
    let (media, bytes, cache) = if path == "/build-manifest.json" {
        let Some(data) = &state.builds.current else {
            return StatusCode::NOT_FOUND.into_response();
        };
        ("application/json", data, "no-store")
    } else if let Some((media, bytes)) = state.builds.files.get(path) {
        (*media, bytes, "public, max-age=31536000, immutable")
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, media),
            (header::CACHE_CONTROL, cache),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes.clone(),
    )
        .into_response()
}

pub(crate) struct HttpState {
    builds: Builds,
    sources: Mutex<BTreeMap<SourceKey, SourceSession>>,
    // Bound large bundles waiting for serialization across all spaces.
    source_reads: Semaphore,
    // Bound the number of transport lookups queued on the reader pool.
    lookups: Arc<Semaphore>,
    compiler: Arc<CompilePool>,
    compile_slots: Arc<Semaphore>,
    compile_frame: usize,
    routes: Routes,
    address: SocketAddr,
    static_dir: PathBuf,
    auth: Auth,
    connections: TaskTracker,
    pub(crate) stopping: CancellationToken,
}

/// Serves the configured assets and WebSockets until the shutdown signal.
/// A production deployment terminates TLS before forwarding to this listener.
pub async fn serve(
    listener: TcpListener,
    config: HttpConfig,
    space: Space,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> HostResult<()> {
    serve_with_compiler(listener, config, space, CompileConfig::default(), shutdown).await
}

/// Serves sessions with one compilation budget across all connections.
pub async fn serve_with_compiler(
    listener: TcpListener,
    config: HttpConfig,
    space: Space,
    compile: CompileConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> HostResult<()> {
    let address = listener.local_addr()?;
    if config.auth.development_enabled() && !address.ip().is_loopback() {
        space.shutdown().await?;
        return Err("Development principals require a loopback listener".into());
    }
    let static_dir = match fs::canonicalize(config.static_dir) {
        Ok(path) => path,
        Err(error) => {
            space.shutdown().await?;
            return Err(error.into());
        }
    };
    if !static_dir.is_dir() {
        space.shutdown().await?;
        return Err("The static asset root must be a directory".into());
    }
    if space.database.starts_with(&static_dir) {
        space.shutdown().await?;
        return Err("The space database must be outside the public asset root".into());
    }
    let members = crate::source::membership(&space.queue, None)
        .await
        .map_err(|_| "Space unavailable")?;
    let routes = Routes::Single(Endpoint {
        roles: config
            .auth
            .pattern_space(&space.queue.id)
            .with_members(&members),
        queue: space.queue.clone(),
        plans: config.plans,
    });
    listen(
        listener,
        static_dir,
        config.auth,
        routes,
        Some(space),
        compile,
        shutdown,
    )
    .await
}

/// Serves the same assets and handshake with a space-scoped API and shared workers.
pub async fn serve_multi(
    listener: TcpListener,
    static_dir: PathBuf,
    auth: Auth,
    config: MultiConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> HostResult<()> {
    serve_multi_with_compiler(
        listener,
        static_dir,
        auth,
        config,
        CompileConfig::default(),
        shutdown,
    )
    .await
}

/// Serves sessions with one compilation budget across all connections.
pub async fn serve_multi_with_compiler(
    listener: TcpListener,
    static_dir: PathBuf,
    auth: Auth,
    config: MultiConfig,
    compile: CompileConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> HostResult<()> {
    if auth.development_enabled() && !listener.local_addr()?.ip().is_loopback() {
        return Err("Development principals require a loopback listener".into());
    }
    let static_dir = static_dir.canonicalize()?;
    if !static_dir.is_dir() {
        return Err("The static asset root must be a directory".into());
    }
    // An empty registration set selects the signed directory deployment.
    // The operator file contains creator limits and plan files only.
    if config.spaces.is_empty() && config.home_plan_hash.is_none() {
        let mut policy: crate::directory::CreationPolicy =
            serde_json::from_slice(&fs::read(config.plans_dir.join("creation.json"))?)?;
        for path in &mut policy.plans {
            *path = config.plans_dir.join(&*path);
        }
        return serve_directory(
            listener,
            static_dir,
            auth,
            config.plans_dir.join("spaces"),
            policy,
            compile,
            shutdown,
        )
        .await;
    }
    use crate::config::{Link, RootLink};
    let mut config = config;
    let (publisher, remote) = match config.home_link.take() {
        Some(RootLink(Link::Reader(reader))) => (None, Some(reader.await?)),
        Some(RootLink(Link::Publisher(send))) => (Some(send), None),
        None => (None, None),
    };
    let (pool, plans) = config.start(&static_dir, &auth, remote)?;
    let pool = Arc::new(pool);
    if let Some(send) = publisher {
        send.send(Arc::downgrade(&pool))
            .map_err(|_| "Home reader stopped")?;
    }
    let routes = Routes::Multi { pool, plans };
    listen(listener, static_dir, auth, routes, None, compile, shutdown).await
}

/// Serves a deployment whose only space publication path is signed create.
pub async fn serve_directory(
    listener: TcpListener,
    static_dir: PathBuf,
    auth: Auth,
    data: PathBuf,
    policy: crate::directory::CreationPolicy,
    compile: CompileConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> HostResult<()> {
    let public = static_dir.canonicalize()?;
    if !public.is_dir()
        || (auth.development_enabled() && !listener.local_addr()?.ip().is_loopback())
    {
        return Err("Invalid directory deployment".into());
    }
    let auth = auth.provision(&public)?;
    if auth.deployment.is_none() {
        return Err("Signed deployment sessions required".into());
    }
    fs::create_dir_all(&data)?;
    let data = data.canonicalize()?;
    if data.starts_with(&public) || public.starts_with(&data) {
        return Err("Space files must be private".into());
    }
    let directory =
        tokio::task::spawn_blocking(move || crate::directory::Directory::open(&data, policy))
            .await??;
    let routes = Routes::Directory(Arc::new(Mutex::new(directory)));
    listen(listener, public, auth, routes, None, compile, shutdown).await
}

async fn listen(
    mut listener: TcpListener,
    static_dir: PathBuf,
    auth: Auth,
    routes: Routes,
    space: Option<Space>,
    compile: CompileConfig,
    shutdown: impl Future<Output = ()> + Send,
) -> HostResult<()> {
    let mut auth = auth.provision(&static_dir)?;
    let builds = match Builds::load(&static_dir, &mut auth) {
        Ok(builds) => builds,
        Err(error) => {
            if let Some(space) = space {
                space.shutdown().await?;
            }
            return Err(error);
        }
    };
    let compile_frame = compile.max_frame_bytes;
    let slots = compile
        .workers
        .saturating_add(compile.queue_capacity)
        .min(Semaphore::MAX_PERMITS);
    let compiler = match CompilePool::new(compile, auth.principals()) {
        Ok(pool) => Arc::new(pool),
        Err(error) => {
            if let Some(space) = space {
                space.shutdown().await?;
            }
            return Err(error);
        }
    };
    let connections = TaskTracker::new();
    let stopping = CancellationToken::new();
    let scoped = Router::new()
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/source/{hash}", get(source))
        .route("/health", get(health))
        .route("/ws", get(websocket));
    let router = match routes {
        Routes::Single(_) => scoped,
        Routes::Directory(_) => Router::new()
            .route("/ws", get(websocket))
            .route("/health", get(socket::alive)),
        Routes::Multi { .. } => Router::new()
            .nest("/spaces/{space}", scoped)
            .route("/ws", get(websocket))
            .route("/health", get(socket::alive)),
    };
    let state = Arc::new(HttpState {
        builds,
        sources: Mutex::default(),
        source_reads: Semaphore::new(8),
        compiler,
        compile_frame,
        compile_slots: Arc::new(Semaphore::new(slots)),
        lookups: Arc::new(Semaphore::new(8)),
        routes,
        address: listener.local_addr()?,
        static_dir,
        auth,
        connections: connections.clone(),
        stopping: stopping.clone(),
    });
    if let Some(pool) = &state.auth.peers {
        pool.attach(Arc::downgrade(&state));
    }
    let router = router
        .route("/.well-known/cf-server", get(socket::description))
        .route("/api/compile", get(compile_socket))
        .route("/auth/dev/{principal}", post(development))
        .route(
            "/dev/sign",
            post(|state, peer, headers, challenge| {
                development(state, peer, Path(0), headers, challenge)
            }),
        )
        .route("/plans/{file}", get(plan))
        .route("/build-manifest.json", get(build_asset))
        .route("/assets/{*path}", get(build_asset))
        .fallback(static_file)
        .with_state(state.clone());
    let mut shutdown = pin!(shutdown);
    let mut http = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            Some(_) = http.join_next() => {},
            (stream, peer) = Listener::accept(&mut listener) => {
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
    let (parked, ()) = tokio::join!(
        async {
            match space {
                Some(space) => space.shutdown().await,
                None => Ok(()),
            }
        },
        drain_http
    );
    connections.close();
    connections.wait().await;
    tokio::task::spawn_blocking(move || drop(state)).await?;
    parked
}

/// Serves one HTTP connection with graceful shutdown until its task is aborted.
async fn serve_connection(stream: TcpStream, router: Router, stopping: CancellationToken) {
    let service = TowerToHyperService::new(router);
    let mut builder = http1::Builder::new();
    builder.timer(TokioTimer::new());
    let mut connection = pin!(
        builder
            .serve_connection(TokioIo::new(stream), service)
            .with_upgrades()
    );
    tokio::select! {
        _ = &mut connection => {}
        _ = stopping.cancelled() => {
            connection.as_mut().graceful_shutdown();
            let _ = connection.await;
        }
    }
}

type Route = Path<BTreeMap<String, String>>;

impl HttpState {
    /// Pins a registered writer while the peer owns a live subscription.
    pub(crate) async fn peer_endpoint(&self, id: SpaceId) -> HostResult<Endpoint> {
        match &self.routes {
            Routes::Single(e) if e.queue.id == id => Ok(e.clone()),
            Routes::Multi { pool, .. } if pool.has_sessions(id) => pool
                .access(id, |root| root.endpoint().cloned())
                .await?
                .ok_or_else(|| "Missing peer endpoint".into()),
            _ => Err("Unknown peer space".into()),
        }
    }

    /// Runs an immutable read at the writer's instance-resolution boundary.
    /// Only the typed result leaves the queue. No writer or reader is retained.
    pub(crate) async fn peer_read<T: Send + 'static>(
        &self,
        queue: &Queue,
        read: impl FnOnce(&Store) -> T + Send + 'static,
    ) -> HostResult<T> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let assets = PlanAssets {
            store_read: Mutex::new(Some(Box::new(move |store| {
                let _ = tx.send(read(store));
            }))),
            ..Default::default()
        };
        let (reply, done) = tokio::sync::oneshot::channel();
        queue
            .pattern(
                PatternCommand::Instances {
                    assets: Arc::new(assets),
                    reply,
                },
                0,
            )
            .map_err(|_| "Space read unavailable")?;
        self.notify_queue(queue);
        tokio::select! {
            _ = self.stopping.cancelled() => Err("Space stopping".into()),
            result = done => { result??; Ok(rx.await?) }
        }
    }

    pub(crate) fn notify_queue(&self, queue: &Queue) {
        if let Routes::Multi { pool, .. } = &self.routes {
            pool.notify(queue.id.as_slice().try_into().expect("registered space"));
        }
    }

    /// Both source transports check live delivery permission on the space worker.
    async fn fetch(
        &self,
        queue: &Queue,
        session: Arc<Session>,
        hash: PlanHash,
    ) -> Result<wire::Fetched, SaveError> {
        let (reply, result) = tokio::sync::oneshot::channel();
        queue.pattern(
            PatternCommand::Fetch {
                session,
                hash,
                reply,
            },
            32,
        )?;
        self.notify_queue(queue);
        result.await.map_err(|_| SaveError::Busy)?
    }

    async fn lookup<T: Send + 'static>(
        &self,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> HostResult<T> {
        match &self.routes {
            Routes::Single(_) => Ok(tokio::task::spawn_blocking(run).await?),
            Routes::Directory(_) => {
                let permit = self.lookups.clone().acquire_owned().await?;
                Ok(tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    run()
                })
                .await?)
            }
            Routes::Multi { pool, .. } => {
                let permit = self.lookups.clone().acquire_owned().await?;
                pool.lookup(move || {
                    let _permit = permit;
                    run()
                })
                .await
            }
        }
    }

    fn target(&self, path: &Route) -> Result<Option<SpaceId>, StatusCode> {
        match &self.routes {
            Routes::Single(_) => Ok(None),
            Routes::Directory(_) => Err(StatusCode::NOT_FOUND),
            Routes::Multi { pool, .. } => path
                .get("space")
                .and_then(|s| crate::auth::decode_hex(s))
                .filter(|id| pool.has_sessions(*id))
                .map(Some)
                .ok_or(StatusCode::NOT_FOUND),
        }
    }

    async fn metadata(&self, path: &Route) -> Result<Metadata, StatusCode> {
        match (&self.routes, self.target(path)?) {
            (Routes::Single(endpoint), _) => Ok(Metadata::read(endpoint)),
            (Routes::Multi { pool, .. }, Some(id)) => pool
                .access(id, |r| r.endpoint().map(Metadata::read))
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                .ok_or(StatusCode::NOT_FOUND),
            _ => Err(StatusCode::NOT_FOUND),
        }
    }
}

/// Capture readiness before the read releases its pin, even with zero idle time.
struct Metadata {
    space: String,
    plans: Arc<PlanAssets>,
    ready: bool,
}

impl Metadata {
    fn read(endpoint: &Endpoint) -> Self {
        Self {
            space: hex(&endpoint.queue.id),
            plans: endpoint.plans.clone(),
            ready: endpoint.queue.is_ready(),
        }
    }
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
        (!nested.contains(&id) && !children.contains(&view.template?)).then_some(id)
    });
    let root = roots.next()?;
    roots.next().is_none().then_some(root)
}

async fn bootstrap(
    State(state): State<Arc<HttpState>>,
    path: Route,
    headers: HeaderMap,
) -> Response {
    let principal = if let Some(deployment) = &state.auth.deployment {
        let Some(actor) =
            socket::token(&headers).and_then(|t| deployment.sessions.unrestricted_principal(&t))
        else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        Some(actor)
    } else {
        None
    };
    let start = move |endpoint: &Endpoint| {
        if let Some(actor) = principal {
            role(actor, &endpoint.roles).filter(|r| *r >= Role::Reader)?;
        }
        let (reply, receive) = tokio::sync::oneshot::channel();
        endpoint
            .queue
            .pattern(
                PatternCommand::Instances {
                    assets: endpoint.plans.clone(),
                    reply,
                },
                0,
            )
            .ok()?;
        Some((endpoint.queue.clone(), receive))
    };
    let pending = match (&state.routes, state.target(&path)) {
        (_, Err(_)) if principal.is_some() => return StatusCode::FORBIDDEN.into_response(),
        (_, Err(status)) => return status.into_response(),
        (Routes::Single(endpoint), _) => start(endpoint),
        (Routes::Multi { pool, .. }, Ok(Some(id))) => pool
            .access(id, move |root| root.endpoint().and_then(start))
            .await
            .ok()
            .flatten(),
        _ => None,
    };
    let Some((queue, receive)) = pending else {
        if principal.is_some() {
            return StatusCode::FORBIDDEN.into_response();
        }
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    state.notify_queue(&queue);
    let Ok(Ok(instances)) = receive.await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if let Some(deployment) = &state.auth.deployment
        && socket::token(&headers).and_then(|t| deployment.sessions.unrestricted_principal(&t))
            != principal
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let body = Json(serde_json::json!({
        "spaceId": hex(&queue.id),
        "instances": instances,
        "viewers": state.auth.viewers()
    }));
    ([(header::CACHE_CONTROL, "no-store")], body).into_response()
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    space: String,
    installed_plan_hashes: Vec<String>,
}

async fn health(State(state): State<Arc<HttpState>>, path: Route) -> Response {
    if state.auth.deployment.is_some() {
        return socket::alive().await;
    }
    let endpoint = match state.metadata(&path).await {
        Ok(e) => e,
        Err(status) => return status.into_response(),
    };
    let ready = endpoint.ready;
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        [(header::CACHE_CONTROL, "no-store")],
        Json(Health {
            status: if ready { "ready" } else { "unavailable" },
            space: endpoint.space,
            installed_plan_hashes: endpoint
                .plans
                .entries
                .keys()
                .map(|hash| hex(&hash.0))
                .collect(),
        }),
    )
        .into_response()
}

#[derive(Serialize)]
struct DevelopmentProof {
    proof: String,
}

async fn development(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(index): Path<usize>,
    headers: HeaderMap,
    Json(challenge): Json<Challenge>,
) -> Response {
    if !state.auth.development_enabled() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !local_origin(&state, peer, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.auth.development_proof(index, &challenge) {
        Some(proof) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(DevelopmentProof { proof }),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Checks the direct peer and binds the browser origin to the listener or
/// the authority preserved by a loopback proxy.
fn local_origin(state: &HttpState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    if !peer.ip().is_loopback() {
        return false;
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next().and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts.next();
    if origins.next().is_some() || hosts.next().is_some() {
        return false;
    }
    let configured = state.auth.dev_origins.get(origin);
    let Some(host) = host else {
        return configured.is_some();
    };
    let Ok(host) = host.to_str() else {
        return false;
    };
    let local =
        host == state.address.to_string() || host == format!("localhost:{}", state.address.port());
    (local && origin.strip_prefix("http://") == Some(host))
        || configured.is_some_and(|authority| local || host == authority.as_str())
}

fn check_socket(
    state: &HttpState,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> Result<(), StatusCode> {
    if state.auth.development_enabled() && !local_origin(state, peer, headers) {
        return Err(if state.auth.dev_origins.is_empty() {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::FORBIDDEN
        });
    }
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
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: RawUpgrade,
) -> Response {
    if let Err(status) = check_socket(&state, peer, &headers) {
        return status.into_response();
    }
    let Ok(slot) = state.compile_slots.clone().try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
        )
            .into_response();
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
            tokio::select! {
                _ = state.stopping.cancelled() => {},
                _ = compile_once(&state, socket, slot) => {},
            }
        })
}

async fn compile_once(
    state: &HttpState,
    mut socket: RawSocket,
    slot: tokio::sync::OwnedSemaphorePermit,
) {
    let Some(principal) = authenticate(&state.auth, &mut socket).await else {
        return;
    };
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
    let message = match result {
        Ok(bytes) => Message::Binary(bytes.into()),
        Err(error) => Message::Text(serde_json::to_string(&error).expect("compile error").into()),
    };
    let _ = timeout(WRITE_DEADLINE, socket.send(message)).await;
}

/// A deployment socket binds the capabilities from the first open to the
/// writer. The session negotiates deployment-wide support at open. Individual
/// deliveries can bring in additional plans from any attached space.
struct WebSocket {
    inner: Transport,
    kind: Option<ClientKind>,
}

type WriteRequest = (Message, tokio::sync::oneshot::Sender<()>);

enum Transport {
    Direct(Box<RawSocket>),
    Scheduled {
        incoming: mpsc::Receiver<Result<Message, axum::Error>>,
        outgoing: mpsc::Sender<WriteRequest>,
    },
}

impl Transport {
    async fn recv(&mut self) -> Option<Result<Message, axum::Error>> {
        match self {
            Self::Direct(socket) => socket.recv().await,
            Self::Scheduled { incoming, .. } => incoming.recv().await,
        }
    }

    async fn send(&mut self, message: Message) -> Result<(), ()> {
        match self {
            Self::Direct(socket) => socket.send(message).await.map_err(|_| ()),
            Self::Scheduled { outgoing, .. } => {
                let (done, reply) = tokio::sync::oneshot::channel();
                outgoing.send((message, done)).await.map_err(|_| ())?;
                reply.await.map_err(|_| ())
            }
        }
    }
}

/// Owns the single writer on a socket carrying both local and remote views.
/// Session control stays unsequenced. Only a successful welcome enables reads.
async fn multiplex(
    mut socket: RawSocket,
    pool: Arc<crate::peers::PeerPool>,
    incoming: mpsc::Sender<Result<Message, axum::Error>>,
    mut outgoing: mpsc::Receiver<WriteRequest>,
) -> Option<()> {
    use crate::peers::host::Scheduler;

    let mut scheduler: Option<Scheduler> = None;
    let mut kind = None;
    let mut seq = 0u64;
    loop {
        let (message, ack) = tokio::select! {
            result = async {
                let permit = incoming.reserve().await.ok()?;
                Some((permit, socket.recv().await?))
            } => {
                let (permit, message) = result?;
                if let Ok(Message::Binary(bytes)) = &message {
                    if let Some(scheduler) = &mut scheduler {
                        if scheduler.route(bytes)? {
                            continue;
                        }
                    } else if kind.is_none() && let Some(Control::Open(open)) = Control::decode(bytes) {
                        kind = Some(open.kind);
                    }
                }
                permit.send(message);
                continue;
            }
            result = outgoing.recv() => {
                let (message, done) = result?;
                if let Message::Binary(bytes) = &message
                    && bytes.get(5) == Some(&15)
                    && let Some(Control::Welcome { token, .. }) = Control::decode(bytes)
                {
                    let engine = matches!(kind, Some(ClientKind::Engine(_)));
                    scheduler = Some(Scheduler::new(&pool, token, engine)?);
                }
                (message, Some(done))
            }
            packet = async { scheduler.as_mut()?.next().await }, if scheduler.is_some() => {
                let bytes = packet?;
                if let Some(ClientKind::Engine(core)) = &kind
                    && matches!(bytes.get(5), Some(4 | 5))
                    && !supports_delivery(core, &bytes)
                {
                    let closing = Control::Closing { reason: Closing::Features, retry_after_ms: None };
                    let _ = timeout(WRITE_DEADLINE, socket.send(Message::Binary(closing.encode()?.into()))).await;
                    return None;
                }
                (Message::Binary(bytes.into()), None)
            }
        };
        let message = match message {
            Message::Binary(bytes) if !matches!(bytes.get(5), Some(13..=19)) => {
                let mut bytes = bytes.to_vec();
                if bytes.get(5) == Some(&4) && ack.is_some() {
                    scheduler.as_ref()?.bind_local(&mut bytes)?;
                }
                seq = seq.checked_add(1)?;
                bytes.get_mut(10..18)?.copy_from_slice(&seq.to_le_bytes());
                Message::Binary(bytes.into())
            }
            other => other,
        };
        timeout(WRITE_DEADLINE, socket.send(message))
            .await
            .ok()?
            .ok()?;
        if let Some(done) = ack {
            let _ = done.send(());
        }
    }
}

impl WebSocket {
    async fn recv(&mut self) -> Option<Result<Message, axum::Error>> {
        let message = self.inner.recv().await?;
        if self.kind.is_none()
            && let Ok(Message::Binary(bytes)) = &message
            && let Some(Control::Open(open)) = Control::decode(bytes)
        {
            self.kind = Some(open.kind);
        }
        Some(message)
    }

    async fn send(&mut self, message: Message) -> Result<(), ()> {
        if let Some(ClientKind::Engine(core)) = &self.kind
            && let Message::Binary(bytes) = &message
            && matches!(bytes.get(5), Some(4 | 5))
            && !supports_delivery(core, bytes)
        {
            let closing = Control::Closing {
                reason: Closing::Features,
                retry_after_ms: None,
            };
            let bytes = closing.encode().expect("closing message");
            self.inner
                .send(Message::Binary(bytes.into()))
                .await
                .map_err(|_| ())?;
            // End the exchange and release its lease without writing the delivery.
            let _ = self.inner.send(Message::Close(None)).await;
            return Err(());
        }
        self.inner.send(message).await.map_err(|_| ())
    }
}

/// Adapts only the deployment endpoint. The compiler and development sockets
/// use the raw WebSocket and their own handshakes.
struct WebSocketUpgrade(RawUpgrade, Option<Arc<crate::peers::PeerPool>>);

impl WebSocketUpgrade {
    fn protocols(self, protocols: [&'static str; 1]) -> Self {
        Self(self.0.protocols(protocols), self.1)
    }

    fn max_message_size(self, size: usize) -> Self {
        Self(self.0.max_message_size(size), self.1)
    }

    fn max_frame_size(self, size: usize) -> Self {
        Self(self.0.max_frame_size(size), self.1)
    }

    fn on_upgrade<F, Fut>(self, callback: F) -> Response
    where
        F: FnOnce(WebSocket) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.0.on_upgrade(move |socket| async move {
            let Some(pool) = self.1.filter(|pool| pool.schedules()) else {
                return callback(WebSocket {
                    inner: Transport::Direct(Box::new(socket)),
                    kind: None,
                })
                .await;
            };
            let (tx, incoming) = mpsc::channel(1);
            let (outgoing, rx) = mpsc::channel(1);
            let inner = Transport::Scheduled { incoming, outgoing };
            tokio::select! {
                _ = callback(WebSocket { inner, kind: None }) => {},
                _ = multiplex(socket, pool, tx, rx) => {},
            }
        })
    }
}

fn supports_delivery(core: &CoreSupport, bytes: &[u8]) -> bool {
    use crate::protocol::ServerMessage;
    use commonfabric_core_ir::plan::decode_hashed_executable;
    fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
        let (field, rest) = bytes.split_first_chunk::<N>()?;
        *bytes = rest;
        Some(*field)
    }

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
    if plans.is_empty() {
        return true;
    }
    let mut table = plans.as_slice();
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
        let Ok((plan, actual)) = decode_hashed_executable(payload) else {
            return false;
        };
        if actual.0 != hash
            || !core.formats.contains(&plan.header.format_version)
            || !core.profiles.contains(&plan.header.execution_profile.0)
        {
            return false;
        }
        table = rest;
    }
    table.is_empty()
}

async fn websocket(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    path: Route,
    upgrade: RawUpgrade,
) -> Response {
    if let Err(status) = check_socket(&state, peer, &headers) {
        return status.into_response();
    }
    if state.auth.deployment.is_some() {
        let pool = state.auth.peers.clone();
        return socket::upgrade(state, headers, WebSocketUpgrade(upgrade, pool));
    }
    let target = match state.target(&path) {
        Ok(id) => id,
        Err(status) => return status.into_response(),
    };
    if matches!(&state.routes, Routes::Single(e) if !e.queue.is_ready()) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let tracked = state.connections.token();
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _tracked = tracked;
            let principal = tokio::select! {
                _ = state.stopping.cancelled() => return,
                principal = authenticate(&state.auth, &mut socket) => principal,
            };
            if let (Routes::Multi { pool, .. }, Some(id), Some(p)) =
                (&state.routes, target, principal)
                && pool.ensure_home(id, p).await.is_err()
            {
                let _ = socket.send(Message::Close(None)).await;
                return;
            }
            let established = match (&state.routes, target, principal) {
                (Routes::Single(endpoint), _, Some(p)) => endpoint
                    .connect(p)
                    .map(|(s, o)| (endpoint.clone(), s, o, None)),
                (Routes::Multi { pool, .. }, Some(id), Some(p)) => pool
                    .access(id, move |root| {
                        let Root::Sessions(endpoint, connections) = root else {
                            return None;
                        };
                        let (session, output) = endpoint.connect(p)?;
                        let browser = crate::exec_core::browser(connections, session.acting);
                        Some((endpoint.clone(), session, output, Some((id, browser))))
                    })
                    .await
                    .ok()
                    .flatten(),
                _ => None,
            };
            let Some((endpoint, session, output, target)) = established else {
                let _ = timeout(WRITE_DEADLINE, socket.send(Message::Close(None))).await;
                return;
            };
            let mut connection = Connection {
                source_token: None,
                queue: endpoint.queue,
                roles: endpoint.roles,
                session,
                state,
                target,
            };
            connection.run(socket, output).await;
        })
}

/// Completes the connection's text handshake before reading application frames.
async fn authenticate(
    auth: &Auth,
    socket: &mut RawSocket,
) -> Option<commonfabric_core_store::events::PrincipalId> {
    let challenge = auth.challenge()?;
    let deadline = challenge.expires.into();
    let message = serde_json::to_string(&challenge.message).ok()?;
    timeout_at(deadline, socket.send(Message::Text(message.into())))
        .await
        .ok()?
        .ok()?;
    let Message::Text(proof) = timeout_at(deadline, socket.recv()).await.ok()??.ok()? else {
        return None;
    };
    auth.authenticate(challenge, proof.as_str())
}

struct Connection {
    roles: SpaceRoles,
    source_token: Option<[u8; 32]>,
    state: Arc<HttpState>,
    target: Option<(SpaceId, commonfabric_core_exec::client::BrowserSession)>,
    queue: Arc<Queue>,
    session: Arc<Session>,
}

impl Endpoint {
    fn connect(
        &self,
        actor: commonfabric_core_store::events::PrincipalId,
    ) -> Option<(Arc<Session>, mpsc::Receiver<Outbound>)> {
        role(actor, &self.roles).filter(|r| *r >= Role::Reader)?;
        self.queue.connect(actor)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(token) = self.source_token {
            self.state
                .sources
                .lock()
                .expect("source sessions")
                .remove(&(token, self.queue.id.clone()));
        }
        self.queue.disconnect(&self.session);
        self.notify();
    }
}

impl Connection {
    fn notify(&self) {
        self.state.notify_queue(&self.queue);
    }

    /// Issues a bearer only on explicit request over the signed connection.
    /// The token identifies the session. The worker checks its live demand.
    fn source_token(&mut self) -> Option<String> {
        if self.source_token.is_none() {
            let mut token = [0; 32];
            getrandom::fill(&mut token).ok()?;
            self.state.sources.lock().expect("source sessions").insert(
                (token, self.queue.id.clone()),
                SourceSession {
                    queue: self.queue.clone(),
                    session: self.session.clone(),
                },
            );
            self.source_token = Some(token);
        }
        self.source_token.map(|token| hex(&token))
    }

    /// Enqueues reads in socket order. A save waits for compilation in its own
    /// task so the same connection can keep processing views and events.
    async fn source_request(&self, message: SourceMessage, saves: &mut JoinSet<()>) -> bool {
        let session = self.session.clone();
        match message {
            SourceMessage::FetchSource {
                request_id,
                space,
                plan_hash,
            } => {
                let Ok(_permit) = self.state.source_reads.try_acquire() else {
                    return false;
                };
                let result = if space != self.queue.id {
                    SourceResult::Refused
                } else {
                    let record = self
                        .state
                        .fetch(&self.queue, session.clone(), PlanHash(plan_hash))
                        .await;
                    match record {
                        Ok(record) => {
                            let Ok(Ok(result)) =
                                self.state.lookup(move || wire::fetched(record)).await
                            else {
                                return false;
                            };
                            result
                        }
                        Err(SaveError::NoSource) => SourceResult::NoSource,
                        Err(SaveError::Refused) => SourceResult::Refused,
                        Err(_) => return false,
                    }
                };
                session.send_source(SourceMessage::SourceReply {
                    seq: 0,
                    request_id,
                    plan_hash,
                    result,
                });
            }
            SourceMessage::SavePattern {
                request_id,
                space,
                bundle,
                lock_mode,
                expected_plan_hash,
            } => {
                let reply = move |result, outcome| {
                    session.send_source(SourceMessage::SavePatternResult {
                        outcome,
                        seq: 0,
                        request_id,
                        result,
                    })
                };
                let actor = self.session.acting.principal;
                let queue = self.queue.clone();
                let state = self.state.clone();
                let Ok(id) = queue.id.as_slice().try_into() else {
                    reply(SaveResult::Refused, None);
                    return true;
                };
                let binding = crate::exec_core::PatternSpace {
                    id,
                    roles: self.roles.clone(),
                };
                if space != queue.id || binding.authorize(actor, None).is_err() {
                    reply(SaveResult::Refused, None);
                    return true;
                }
                let Ok(slot) = state.compile_slots.clone().try_acquire_owned() else {
                    reply(
                        SaveResult::Busy {
                            retry_after_ms: 100,
                        },
                        None,
                    );
                    return true;
                };
                saves.spawn(async move {
                    let _slot = slot;
                    let notify = || state.notify_queue(&queue);
                    let receipt = std::sync::OnceLock::new();
                    let mut service = PatternService::from_queue(
                        queue.clone(),
                        binding,
                        &state.compiler,
                        Arc::new(NativeEmitter),
                    );
                    service.receipt = Some(&receipt);
                    let result = service
                        .save_request(actor, bundle, lock_mode, expected_plan_hash, &notify)
                        .await;
                    let outcome = receipt.into_inner().map(|mut receipt| {
                        receipt.request = Some(request_id);
                        Box::new(receipt)
                    });
                    reply(result, outcome);
                });
            }
            _ => return false,
        }
        true
    }

    async fn run(&mut self, mut socket: RawSocket, mut output: mpsc::Receiver<Outbound>) {
        let mut saves = JoinSet::new();
        let mut changes = match &self.state.routes {
            Routes::Multi { pool, .. }
                if self.target.as_ref().is_some_and(|(id, _)| {
                    *id != crate::exec_core::roots::address(self.session.acting.principal)
                }) =>
            {
                pool.watch_home(self.session.acting.principal)
            }
            _ => None,
        };
        loop {
            tokio::select! {
                biased;
                _ = self.state.stopping.cancelled(), if self.target.is_some() => break,
                _ = self.session.closed.cancelled() => break,
                _ = self.session.finished.cancelled() => {
                    output.close();
                    let _ = timeout(WRITE_DEADLINE, async {
                        while let Some(bytes) = self.session.next_write(output.try_recv().ok()) {
                            socket.send(Message::Binary(bytes.into())).await?;
                        }
                        socket.send(Message::Close(None)).await
                    }).await;
                    break;
                }
                Ok(())=async {changes.as_mut().unwrap().changed().await}, if changes.is_some()=>{
                    self.queue.source_changed(self.session.acting.id);
                    self.state.notify_queue(&self.queue);
                }
                Some(result) = saves.join_next() => { if result.is_err() { break; } }
                Some(wake) = output.recv() => {
                    if let Some(bytes) = self.session.next_write(Some(wake)) {
                        let send = socket.send(Message::Binary(bytes.into()));
                        tokio::pin!(send);
                        tokio::select! {
                            _ = self.session.closed.cancelled() => break,
                            result = &mut send => if result.is_err() { break; },
                            _ = self.state.stopping.cancelled() => {
                                if !matches!(timeout(WRITE_DEADLINE, send).await, Ok(Ok(()))) { break; }
                            }
                        }
                    }
                    if self.session.begin_resync() {
                        self.queue.resync(self.session.acting.id);
                        self.notify();
                    }
                }
                message = socket.recv(), if self.session.has_reply_capacity() => {
                    match message {
                        Some(Ok(Message::Binary(bytes))) => {
                            let message = match ClientMessage::decode_scoped(&bytes) {
                                Ok((message,_,None)) => message,
                                Ok((_,_,Some(_)))=>break,
                                Err(DecodeError::Unknown { .. }) => continue,
                                Err(DecodeError::Invalid(_)) => {
                                    let Some((message,_)) = SourceMessage::decode_with(&bytes).filter(|(_,o)|*o==Default::default()) else {
                                        let close = socket.send(Message::Close(None));
                                        let _ = timeout(WRITE_DEADLINE, close).await;
                                        break;
                                    };
                                    self.session.expect_reply();
                                    if !self.source_request(message, &mut saves).await { break; }
                                    continue;
                                }
                            };
                            if !matches!(message, ClientMessage::Unsubscribe(_)) {
                                self.session.expect_reply();
                            }
                            // Retry delivery can finish in the queue before event preparation.
                            if let ClientMessage::Event(event) = &message
                                && !crate::exec_core::is_refresh(event)
                                && !role(self.session.acting.principal, &self.roles).is_some_and(Role::can_write)
                            {
                                use crate::protocol::{EventOutcome, FrameMessage, ReasonClass, ServerMessage};
                                self.session.send(ServerMessage::Frame(FrameMessage {
                                    outcomes: vec![EventOutcome {
                                        client_event_id: event.client_event_id.clone(),
                                        kind: crate::queue::rejected(ReasonClass::Policy),
                                    }],
                                    ..Default::default()
                                }));
                                continue;
                            }
                            if let ClientMessage::Subscribe(request) = &message
                                && request.space != self.queue.id
                                && let (Routes::Multi { pool, .. }, Some((id, browser))) = (&self.state.routes, &self.target)
                            {
                                let reply = pool.snapshot(
                                    *id, self.session.acting, browser.clone(), request.clone()
                                ).await;
                                self.session.send(reply);
                                continue;
                            }
                            let queue = self.queue.clone();
                            let session = self.session.clone();
                            let size = bytes.len();
                            let result = self.state.lookup(move || queue.request(session, message, size)).await;
                            self.notify();
                            match result {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => {
                                    eprintln!("Space admission failed: {error}");
                                    self.queue.stop();
                                    self.notify();
                                    break;
                                }
                                Err(error) => {
                                    eprintln!("Space admission task failed: {error}");
                                    self.queue.stop();
                                    self.notify();
                                    break;
                                }
                            }
                        }
                        Some(Ok(Message::Text(text))) if text == "source-token" => {
                            let Some(token) = self.source_token() else { break };
                            let send = socket.send(Message::Text(token.into()));
                            if !matches!(timeout(WRITE_DEADLINE, send).await, Ok(Ok(()))) {
                                break;
                            }
                        }
                        Some(Ok(Message::Ping(bytes))) => {
                            let send = socket.send(Message::Pong(bytes));
                            if !matches!(timeout(WRITE_DEADLINE, send).await, Ok(Ok(()))) {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        _ => break,
                    }
                }
            }
        }
    }
}

/// GET /api/source/{hash} under the same space prefix as /ws. Authorization
/// uses the bearer issued to the session holding the requested plan.
async fn source(State(state): State<Arc<HttpState>>, path: Route, headers: HeaderMap) -> Response {
    let refused = || {
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"status":"refused"})),
        )
            .into_response()
    };
    let Some(token) = socket::token(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if let Some(deployment) = &state.auth.deployment
        && deployment.sessions.unrestricted_principal(&token).is_none()
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let id = match (&state.routes, state.target(&path)) {
        (Routes::Single(e), _) => e.queue.id.clone(),
        (_, Ok(Some(id))) => id.to_vec(),
        _ => return refused(),
    };
    let source = {
        let sources = state.sources.lock().expect("source sessions");
        if let Some(source) = sources.get(&(token, id)) {
            source.clone()
        } else if state.auth.deployment.is_some() || sources.keys().any(|(key, _)| *key == token) {
            return refused();
        } else {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    };
    let SourceSession { queue, session } = source;
    let Some(hash) = path
        .get("hash")
        .and_then(|value| crate::auth::decode_hex(value))
        .map(PlanHash)
    else {
        return refused();
    };
    let Ok(_permit) = state.source_reads.try_acquire() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let response = match state.fetch(&queue, session, hash).await {
        Ok(record) => state
            .lookup(move || source_response(hash, record))
            .await
            .unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response()),
        Err(SaveError::Refused) => refused(),
        Err(SaveError::NoSource) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"status":"no_source"})),
        )
            .into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if let Some(deployment) = &state.auth.deployment
        && deployment.sessions.unrestricted_principal(&token).is_none()
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ([(header::CACHE_CONTROL, "no-store")], response).into_response()
}

/// Returns source text directly when the compiler codec is available. Opaque
/// bundles and file manifests also retain their exact stored representation.
fn source_response(hash: PlanHash, wire::Fetched { record, history }: wire::Fetched) -> Response {
    #[derive(Serialize)]
    struct Record<'a> {
        status: &'static str,
        plan_hash: String,
        entry: &'a str,
        compiler_version: &'a str,
        bundle_hash: String,
        export: &'a str,
        debug: Option<&'a [u8]>,
        history: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        bytes: Option<&'a [u8]>,
        #[serde(flatten)]
        contents: serde_json::Value,
    }

    let bundle = decode_bundle(&record).ok();
    let opaque = bundle.is_none() || record.files.is_some();
    let contents = if let Some(bundle) = bundle {
        serde_json::json!({"modules":bundle.modules,"lock":bundle.lock,"root":bundle.entry})
    } else if let Some(files) = &record.files {
        serde_json::json!({"modules":files.modules,"lock":files.lock,"root":files.entry})
    } else {
        serde_json::json!({})
    };
    Json(Record {
        status: "ok",
        plan_hash: hex(&hash.0),
        entry: &record.entry,
        compiler_version: &record.compiler_version,
        bundle_hash: hex(&record.bundle_hash),
        export: &record.export,
        debug: record.debug.as_deref(),
        history: history
            .iter()
            .map(|item| {
                serde_json::json!({
                    "plan_hash": hex(&item.plan_hash),
                    "bundle_hash": hex(&item.bundle_hash),
                    "same_bundle": item.same_bundle,
                })
            })
            .collect(),
        bytes: opaque.then_some(&record.bytes),
        contents,
    })
    .into_response()
}

async fn plan(State(state): State<Arc<HttpState>>, Path(file): Path<String>) -> Response {
    if state.auth.deployment.is_some() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(hash) = file
        .strip_suffix(".plan")
        .and_then(crate::auth::decode_hex::<32>)
        .map(PlanHash)
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let plans = match &state.routes {
        Routes::Single(endpoint) => endpoint.plans.clone(),
        Routes::Directory(_) => return StatusCode::NOT_FOUND.into_response(),
        Routes::Multi { plans, .. } => {
            if !plans.hashes.contains_key(&hash)
                && !plans.imports.lock().is_ok_and(|m| m.contains_key(&hash))
            {
                return StatusCode::NOT_FOUND.into_response();
            }
            let plans = plans.clone();
            let Ok(Ok(assets)) = state.lookup(move || plans.for_asset(hash)).await else {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            assets
        }
    };
    let asset = plans.entries.get(&hash);
    match asset {
        Some(asset) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            asset.bytes.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn static_file(State(state): State<Arc<HttpState>>, request: Request) -> Response {
    if request.method() != axum::http::Method::GET && request.method() != axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let target = request.uri().path().trim_start_matches('/');
    let target = if target.is_empty() {
        "index.html"
    } else {
        target
    };
    let Ok(target) = percent_encoding::percent_decode_str(target).decode_utf8() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(path) = tokio::fs::canonicalize(state.static_dir.join(target.as_ref())).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !path.starts_with(&state.static_dir)
        || !path.is_file()
        || path.starts_with(state.static_dir.join("assets"))
        || path == state.static_dir.join("build-manifest.json")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ServeFile::new(path).try_call(request).await {
        Ok(response) => {
            let mut response = response.map(Body::new);
            response.headers_mut().insert(
                header::X_CONTENT_TYPE_OPTIONS,
                "nosniff".parse().expect("static header"),
            );
            response
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
