//! Operator-supplied bindings for a parked directory and its shared pools.

use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_store::events::PrincipalId;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use crate::{
    HostResult,
    auth::{decode_hex, parse_did},
    directory::SpaceDirectory,
    exec_core::Bootstrap,
    queue::Limits,
    runtime::{
        SpaceRuntime,
        browser::{Browser, Catalog, Deadline},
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

/// Settings shared by all registered spaces.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultiConfig {
    pub spaces: Vec<Registration>,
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

impl MultiConfig {
    pub(crate) fn start(
        self,
        public: &Path,
        principals: Vec<PrincipalId>,
    ) -> HostResult<(SpaceRuntime<Browser>, Arc<Catalog>)> {
        if self.spaces.is_empty() {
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
        let mut spaces = Vec::with_capacity(self.spaces.len());
        let mut registrations = self.spaces;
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
                exports.insert(id, crate::exec_core::across::Source::new(export)?);
            }
            let mut schedule = commonfabric_core_store::park::ParkSchedule::default();
            if let Some(d) = entry.deadline {
                let key = parse_did(&d.installer).ok_or("Invalid rule installer")?;
                let installer = PrincipalId(key.to_bytes());
                if !principals.contains(&installer) {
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
            catalog.hashes.entry(hash).or_default();
            spaces.push((id, hash));
        }

        for source in exports.values() {
            if directory.path(source.consumer).is_none() || exports.contains_key(&source.consumer) {
                return Err("Expected a registered browser consumer".into());
            }
        }
        let plans = Arc::new(catalog);
        let core = Browser {
            plans: plans.clone(),
            spaces,
            deadlines,
            exports,
            principals,
            bootstrap: self.bootstrap,
            idle: Duration::from_millis(self.idle_ms),
        };
        Ok((
            SpaceRuntime::start_with_sync_workers(
                directory,
                core,
                self.limits,
                self.workers,
                self.readers,
                self.sync_workers,
            )?,
            plans,
        ))
    }
}
