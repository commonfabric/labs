//! Operator-supplied bindings for a parked directory and its shared pools.

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_store::events::PrincipalId;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use crate::{
    HostResult,
    auth::{decode_hex, parse_did},
    connectors::Registry,
    directory::SpaceDirectory,
    exec_core::Bootstrap,
    queue::Limits,
    runtime::{
        SpaceRuntime,
        browser::{Browser, Catalog, Deadline, PoolEffects},
    },
};

/// One persistent space and the executable to install on first demand.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub space_id: String,
    pub plan_hash: String,
    #[serde(default)]
    pub libraries: Vec<String>,
    pub sqlite_path: PathBuf,
    pub deadline: Option<ScheduledRule>,
    pub read_only_export: Option<ExportConfig>,
    #[serde(default)]
    pub bootstrap: Option<Bootstrap>,
}

/// A source-side binding to an existing durable grant and verified export.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportConfig {
    pub consumer: String,
    pub resource: String,
    pub grant: String,
    pub view: u32,
    pub index: u32,
}

/// An operator's persisted wake index for an installed, one-shot clock rule.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledRule {
    pub rule_id: u32,
    pub installer: String,
    pub due_ms: u64,
}

type Peer = std::sync::Weak<SpaceRuntime<Browser>>;

/// Connects independent HTTP servers in a trusted host. Only the home
/// server owns the databases and can publish committed source images.
pub struct RootLink(pub(crate) Link);
pub(crate) enum Link {
    Publisher(tokio::sync::oneshot::Sender<Peer>),
    Reader(tokio::sync::oneshot::Receiver<Peer>),
}

impl RootLink {
    /// The first end belongs to the home server and the second to its reader.
    pub fn pair() -> (Self, Self) {
        let (send, receive) = tokio::sync::oneshot::channel();
        (Self(Link::Publisher(send)), Self(Link::Reader(receive)))
    }
}

/// Settings shared by all registered spaces.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultiConfig {
    pub spaces: Vec<Registration>,
    #[serde(skip)]
    effects: Option<Bindings>,
    #[serde(skip)]
    pub home_link: Option<RootLink>,
    pub home_plan_hash: Option<String>,
    #[serde(default)]
    pub home_bootstrap: Bootstrap,
    pub plans_dir: PathBuf,
    #[serde(default = "workers")]
    pub workers: usize,
    #[serde(default = "readers")]
    pub readers: usize,
    #[serde(default = "sync_workers")]
    pub sync_workers: usize,
    #[serde(default = "idle_ms")]
    pub idle_ms: u64,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub bootstrap: Bootstrap,
}

fn workers() -> usize {
    4
}
fn readers() -> usize {
    2
}
fn sync_workers() -> usize {
    4
}
fn idle_ms() -> u64 {
    30_000
}

// The HTTP directory opener receives only the canonical data path and
// creation policy. Scope the handoff to the lifetime of the serving config.
static DIRECTORY_EFFECTS: Mutex<BTreeMap<PathBuf, Weak<Registry>>> = Mutex::new(BTreeMap::new());

enum Bindings {
    Pool(Box<Registry>),
    Directory(DirectoryEffects),
}

struct DirectoryEffects {
    root: PathBuf,
    _registry: Arc<Registry>,
}

impl Drop for DirectoryEffects {
    fn drop(&mut self) {
        DIRECTORY_EFFECTS
            .lock()
            .expect("directory effects")
            .remove(&self.root);
    }
}

pub(crate) fn directory_effects(path: &Path) -> Arc<Registry> {
    DIRECTORY_EFFECTS
        .lock()
        .expect("directory effects")
        .get(path)
        .and_then(Weak::upgrade)
        .unwrap_or_default()
}

impl MultiConfig {
    /// Installs operator bindings for the lifetime of the deployment.
    pub fn bind_effects(&mut self, registry: Registry) -> HostResult<()> {
        if self.effects.is_some() {
            return Err("Effects already configured".into());
        }
        if !self.spaces.is_empty() || self.home_plan_hash.is_some() {
            self.effects = Some(Bindings::Pool(Box::new(registry)));
            return Ok(());
        }
        let root = self.plans_dir.canonicalize()?.join("spaces");
        if root.is_symlink() {
            return Err("Invalid directory effects path".into());
        }
        let registry = Arc::new(registry);
        let mut bindings = DIRECTORY_EFFECTS.lock().expect("directory effects");
        if bindings.contains_key(&root) {
            return Err("Directory already has effect bindings".into());
        }
        bindings.insert(root.clone(), Arc::downgrade(&registry));
        self.effects = Some(Bindings::Directory(DirectoryEffects {
            root,
            _registry: registry,
        }));
        Ok(())
    }

    pub(crate) fn start(
        self,
        public: &Path,
        auth: &crate::auth::Auth,
        remote: Option<Peer>,
    ) -> HostResult<(SpaceRuntime<Browser>, Arc<Catalog>)> {
        let principals = auth.principals();
        if self.spaces.is_empty() && self.home_plan_hash.is_none() {
            return Err("Configure at least one space".into());
        }
        self.limits.validate()?;
        let mut catalog = Catalog {
            dir: self.plans_dir,
            imports: Default::default(),
            hashes: Default::default(),
            libraries: Default::default(),
        };
        let mut directory = SpaceDirectory::with_capacity(self.spaces.len());
        let mut paths = BTreeSet::new();
        let mut exports = BTreeMap::new();
        let mut deadlines = BTreeMap::new();
        let mut bootstraps = BTreeMap::new();
        let mut spaces = Vec::with_capacity(self.spaces.len());
        let mut registrations = self.spaces;
        let mut homes = BTreeMap::new();
        if let Some(hash) = self.home_plan_hash {
            for &owner in &principals {
                let space = crate::exec_core::roots::address(owner);
                let id = crate::auth::hex(&space);
                homes.insert(
                    space,
                    crate::exec_core::roots::Home {
                        owner,
                        updates: tokio::sync::watch::channel(None).0,
                    },
                );
                registrations.push(Registration {
                    space_id: id.clone(),
                    plan_hash: hash.clone(),
                    libraries: vec![],
                    sqlite_path: catalog.dir.join("homes").join(format!("{id}.sqlite")),
                    deadline: None,
                    read_only_export: None,
                    bootstrap: None,
                });
            }
        }
        registrations.sort_unstable_by(|a, b| a.space_id.cmp(&b.space_id));
        for entry in registrations {
            let id =
                decode_hex::<32>(&entry.space_id).ok_or("Expected a lowercase 32-byte space_id")?;
            let hash = PlanHash(
                decode_hex(&entry.plan_hash).ok_or("Expected a lowercase 32-byte plan_hash")?,
            );
            let path = entry.sqlite_path;
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::create_dir_all(parent)?;
            let path = parent
                .canonicalize()?
                .join(path.file_name().ok_or("Invalid database name")?);
            if path.starts_with(public) || path.is_symlink() || !paths.insert(path.clone()) {
                return Err("Each database must have a distinct private path".into());
            }
            if let Some(export) = entry.read_only_export {
                if entry.deadline.is_some() {
                    return Err("A snapshot source cannot schedule a write".into());
                }
                if entry.bootstrap.is_some() {
                    return Err("A snapshot source cannot install a bootstrap".into());
                }
                exports.insert(id, crate::exec_core::across::Source::new(export)?);
            }
            let mut schedule = commonfabric_core_store::park::ParkSchedule::default();
            if let Some(d) = entry.deadline {
                let key = parse_did(&d.installer).ok_or("Invalid rule installer")?;
                let installer = PrincipalId(key.to_bytes());
                if commonfabric_core_exec::roles::role(installer, auth.signers()).is_none() {
                    return Err("Unauthorized rule installer".into());
                }
                schedule.next_due = Some(
                    std::time::UNIX_EPOCH
                        .checked_add(Duration::from_millis(d.due_ms))
                        .ok_or("Invalid deadline")?,
                );
                deadlines.insert(
                    id,
                    Deadline {
                        rule: commonfabric_core_ir::plan::RuleId(d.rule_id),
                        installer,
                        due_ms: d.due_ms,
                    },
                );
            }
            directory.register(id, path, schedule)?;
            let libraries = entry
                .libraries
                .iter()
                .map(|s| decode_hex(s).map(PlanHash).ok_or("Invalid library hash"))
                .collect::<Result<Vec<_>, _>>()?;
            if catalog
                .libraries
                .insert(hash, libraries.clone())
                .is_some_and(|prior| prior != libraries)
            {
                return Err("Inconsistent plan bundle".into());
            }
            if let Some(bootstrap) = entry.bootstrap {
                bootstraps.insert(id, bootstrap);
            }
            catalog.hashes.entry(hash).or_default();
            spaces.push((id, hash));
        }

        for source in exports.values() {
            if directory.path(source.consumer).is_none() || exports.contains_key(&source.consumer) {
                return Err("Expected a registered browser consumer".into());
            }
        }
        let plans = Arc::new(catalog);
        let homes = if let Some(peer) = &remote {
            let sources = peer.upgrade().ok_or("Home server stopped")?.home_sources();
            if !homes.is_empty() || spaces.iter().any(|(id, _)| sources.contains_key(id)) {
                return Err("Conflicting home registrations".into());
            }
            sources
        } else {
            Arc::new(homes)
        };
        let roles = spaces
            .iter()
            .map(|(id, _)| (*id, auth.pattern_space(id)))
            .collect();
        let effects = match self.effects {
            Some(Bindings::Pool(registry)) => Some(PoolEffects::new(*registry)?),
            Some(Bindings::Directory(binding)) => {
                return Err(format!(
                    "Expected directory deployment at {}",
                    binding.root.display()
                )
                .into());
            }
            None => None,
        };
        let core = Browser {
            effects,
            roles,
            homes,
            remote,
            home_bootstrap: self.home_bootstrap,
            plans: plans.clone(),
            spaces,
            deadlines,
            exports,
            principals,
            bootstrap: self.bootstrap,
            bootstraps,
            idle: Duration::from_millis(self.idle_ms),
        };
        let pool = SpaceRuntime::start_with_sync_workers(
            directory,
            core,
            self.limits,
            self.workers,
            self.readers,
            self.sync_workers,
        )?;
        pool.resume_effects()?;
        Ok((pool, plans))
    }
}

/// Native peer transport and its private operator endpoint. Each pin needs
/// its own raw 32-byte pair secret outside the static asset tree.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct PeerConfig {
    pub peer_listen: Option<SocketAddr>,
    #[serde(deserialize_with = "pins")]
    pub known_peers: BTreeMap<MlDsa65Did, SocketAddr>,
    #[serde(deserialize_with = "pins")]
    pub peer_secrets: BTreeMap<MlDsa65Did, PathBuf>,
    pub peer_exports: Vec<PeerExport>,
    pub peer_inputs: Vec<PeerInput>,
    pub peer_homes: Vec<PeerHome>,
    pub peer_socket: bool,
}

/// Binds a verified query input to a pinned export. The executable supplies
/// the field projection and the operators that combine the input rows.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerInput {
    pub space_id: String,
    pub plan_hash: String,
    pub view: u32,
    pub input: u32,
    pub peer: String,
    pub source_space: String,
    pub generation: u64,
    pub export_view: u32,
    pub resource: String,
    pub grant: String,
}

/// Omitting `sqlite_path` selects the registered writer for this space.
/// Only `trust_sessions` lets the pinned consumer attest a session principal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerExport {
    pub space_id: String,
    pub sqlite_path: Option<PathBuf>,
    #[serde(default)]
    pub trust_sessions: bool,
    pub plan_hash: String,
    pub peer: String,
    pub resource: String,
    pub grant: String,
    pub view: u32,
    pub index: u32,
    #[serde(default)]
    pub parameters: Vec<u32>,
}

/// A home publishes its permanent revocations to one configured reader.
/// Only the authority has a pre-provisioned private journal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerHome {
    pub issuer: String,
    pub peer: String,
    pub generation: u64,
    pub journal: Option<PathBuf>,
}

fn pins<'de, D, T>(d: D) -> Result<BTreeMap<MlDsa65Did, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    BTreeMap::<String, T>::deserialize(d)?
        .into_iter()
        .map(|(id, value)| Ok((id.parse().map_err(serde::de::Error::custom)?, value)))
        .collect()
}

impl PeerConfig {
    /// Rejects conflicting operator bindings before opening any connections.
    pub fn with_peer(mut self, did: MlDsa65Did, address: SocketAddr) -> HostResult<Self> {
        if self.known_peers.insert(did, address).is_some() {
            return Err("Duplicate peer DID".into());
        }
        Ok(self)
    }

    /// Keeps HTTP-only deployments independent of peer key provisioning.
    pub fn enabled(&self) -> bool {
        self.peer_listen.is_some()
            || !self.known_peers.is_empty()
            || !self.peer_secrets.is_empty()
            || !self.peer_exports.is_empty()
            || !self.peer_inputs.is_empty()
            || !self.peer_homes.is_empty()
            || self.peer_socket
    }
}
