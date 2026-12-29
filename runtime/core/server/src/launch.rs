//! Loads an operator deployment and runs its listener until shutdown.

mod services;

use crate::{
    HostResult,
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    connectors::DailyLimits,
    directory::{CreationPolicy, Directory},
    http,
    lifecycle::{Features, SessionConfig, Sessions},
};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{net::TcpListener, signal, sync::oneshot};

/// Command-line settings take precedence over the environment and file.
#[derive(Default)]
pub struct Options {
    pub base: PathBuf,
    pub listen: Option<SocketAddr>,
    pub assets: Option<PathBuf>,
    pub compile_mode: Option<CompileMode>,
    pub dev_origins: Vec<String>,
    pub dev_reload: bool,
    /// Replaces the network of this machine in a test of downloads (EFFECT-76).
    /// No configuration can name one.
    pub network: Option<std::sync::Arc<dyn commonfabric_core_fetch::Network>>,
}

/// The stack of every thread of the server that may evaluate a pattern: the
/// directory and engine workers, the projection pool, the thread that opens and
/// parks spaces, and the threads of [`runtime`], whose blocking threads run the
/// work that waits for another space or for a time. An evaluation nests as deeply
/// as the pattern's calls, queries and values do.
pub const EVALUATION_STACK_BYTES: usize = 8 << 20;

/// Builds the runtime that a server runs on.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(EVALUATION_STACK_BYTES)
        .build()
}

/// What a local client needs from a server that has started.
pub struct Ready {
    pub address: SocketAddr,
    pub identity: String,
    /// The longest lifetime of an agent's delegation that this server accepts.
    pub acts_for_ms: u64,
    pub stop: oneshot::Sender<()>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default = "local_address")]
    listen: SocketAddr,
    static_dir: Option<PathBuf>,
    signing_seed_file: Option<PathBuf>,
    authority: Option<String>,
    creation_file: Option<PathBuf>,
    creation: Option<CreationPolicy>,
    #[serde(default)]
    services: BTreeMap<String, services::Service>,

    /// How many paid requests each space sends in a day.
    #[serde(default)]
    daily_limits: DailyLimits,

    /// Identifies stored answers. Only `services` configures connectors.
    sinks: Option<serde_json::Value>,
    #[serde(default)]
    release_by_gesture: bool,
    #[serde(default)]
    skip_for_integrity: bool,
    #[serde(default)]
    dev_reload: bool,
    valid_for_ms: Option<u64>,
    events_per_second: Option<u32>,
    presence: Option<commonfabric_core_protocol::presence::PresenceLimits>,
    data_dir: Option<PathBuf>,
    server: Option<String>,
    max_sessions: Option<u32>,
    lifetime_ms: Option<u64>,
    represents_ms: Option<u64>,
    acts_for_ms: Option<u64>,
    reads_for_ms: Option<u64>,
    #[serde(default)]
    dev_origins: Vec<String>,
    #[serde(default)]
    host_origins: Vec<String>,
    #[serde(default)]
    compile: CompileConfig,
    #[serde(default)]
    features: Features,
}

fn setting(name: &str) -> HostResult<Option<String>> {
    match env::var(format!("CF_{name}")) {
        Ok(s) => Ok(Some(s)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn json_setting<T: DeserializeOwned>(name: &str) -> HostResult<Option<T>> {
    setting(name)?
        .map(|s| serde_json::from_str(&s).map_err(|e| format!("Invalid CF_{name}: {e}").into()))
        .transpose()
}

/// Resolves the deployment's directory worker budget. I/O-bound installations
/// can allow more concurrent turns than there are CPUs.
pub fn directory_workers() -> HostResult<usize> {
    worker_count(
        std::thread::available_parallelism().ok().map(usize::from),
        json_setting("DIRECTORY_WORKERS")?,
    )
}

fn worker_count(parallelism: Option<usize>, configured: Option<usize>) -> HostResult<usize> {
    const MAX: usize = 128;
    match configured {
        Some(count @ 1..=MAX) => Ok(count),
        Some(_) => Err(format!("CF_DIRECTORY_WORKERS must be between 1 and {MAX}").into()),
        None => Ok(parallelism.unwrap_or(8).clamp(8, 32)),
    }
}

impl Config {
    /// Reapplies the same feature overrides on SIGHUP.
    fn read(path: &Path) -> HostResult<Self> {
        let mut config: Self = serde_json::from_slice(&fs::read(path)?)?;
        macro_rules! override_json {
            ($name:literal, $target:expr) => {
                if let Some(value) = json_setting($name)? {
                    $target = value;
                }
            };
        }
        override_json!("FEATURES", config.features);
        override_json!("OFFERS", config.features.offers);
        override_json!("REQUIRES", config.features.requires);
        config.features.validate()?;
        override_json!("DEV_ORIGINS", config.dev_origins);
        override_json!("HOST_ORIGINS", config.host_origins);
        if env::var_os("CF_CREATION_FILE").is_some() {
            config.creation = None;
        }
        override_json!("CREATION", config.creation);
        override_json!("PRESENCE", config.presence);
        override_json!("MAX_SESSIONS", config.max_sessions);
        override_json!("LIFETIME_MS", config.lifetime_ms);
        override_json!("VALID_FOR_MS", config.valid_for_ms);
        override_json!("EVENTS_PER_SECOND", config.events_per_second);
        override_json!("REPRESENTS_MS", config.represents_ms);
        override_json!("ACTS_FOR_MS", config.acts_for_ms);
        override_json!("READS_FOR_MS", config.reads_for_ms);
        override_json!("COMPILE", config.compile);
        let c = &mut config.compile;
        override_json!("COMPILE_WORKERS", c.workers);
        override_json!("COMPILE_QUEUE_CAPACITY", c.queue_capacity);
        override_json!("COMPILE_QUEUED_PER_PRINCIPAL", c.queued_per_principal);
        override_json!("COMPILE_PER_MINUTE", c.per_minute);
        override_json!("COMPILE_MAX_FRAME_BYTES", c.max_frame_bytes);
        override_json!("COMPILE_MAX_MODULE_BYTES", c.max_module_bytes);
        override_json!("COMPILE_TIMEOUT_MS", c.timeout_ms);
        override_json!("COMPILE_CPU_SECONDS", c.cpu_seconds);
        override_json!("COMPILE_MEMORY_BYTES", c.memory_bytes);
        override_json!("COMPILE_LIMITS", c.limits);
        override_json!("COMPILE_LIMITS_MAX_MODULES", c.limits.max_modules);
        override_json!("COMPILE_LIMITS_MAX_TOTAL_BYTES", c.limits.max_total_bytes);
        override_json!(
            "COMPILE_LIMITS_MAX_NESTING_DEPTH",
            c.limits.max_nesting_depth
        );
        override_json!("COMPILE_LIMITS_WORK_BUDGET", c.limits.work_budget);
        if let Some(mode) = setting("COMPILE_MODE")? {
            c.mode = serde_json::from_value(mode.into())?;
        }
        if let Some(listen) = setting("LISTEN")? {
            config.listen = listen.parse()?;
        }
        if let Some(value) = setting("DEV_RELOAD")? {
            config.dev_reload = match value.as_str() {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return Err("Expected a boolean for CF_DEV_RELOAD".into()),
            };
        }
        config.server = setting("SERVER_DID")?.or(config.server);
        config.authority = setting("AUTHORITY")?.or(config.authority);
        Ok(config)
    }
}

fn local_address() -> SocketAddr {
    ([127, 0, 0, 1], 8090).into()
}

/// Resolves file settings against the deployment and overrides against the caller.
fn location(base: &Path, name: &str, path: Option<PathBuf>) -> Option<PathBuf> {
    env::var_os(format!("CF_{name}"))
        .map(PathBuf::from)
        .or_else(|| path.map(|p| base.join(p)))
}

/// Signals readiness from the accept loop so development setup can use a real session.
pub async fn serve(
    path: PathBuf,
    options: Options,
    ready: Option<oneshot::Sender<Ready>>,
) -> HostResult<()> {
    let mut config = Config::read(&path)?;
    let base = &options.base;
    let listen = options.listen.unwrap_or(config.listen);
    let data = location(base, "DATA_DIR", config.data_dir)
        .ok_or("Missing data_dir")?
        .canonicalize()?;
    let assets = options
        .assets
        .or_else(|| location(base, "STATIC_DIR", config.static_dir));
    #[cfg(feature = "embed-assets")]
    let embedded = assets.is_none();
    let public = if let Some(dir) = assets {
        dir.canonicalize()?
    } else {
        let dir = data.join("public");
        if dir.is_symlink() {
            return Err("Invalid public directory".into());
        }
        fs::create_dir_all(&dir)?;
        dir
    };
    let seed = location(base, "SIGNING_SEED_FILE", config.signing_seed_file)
        .ok_or("CF_SIGNING_SEED_FILE is required")?;
    let mut settings = SessionConfig {
        authority: config.authority,
        features: config.features,
        presence: config.presence,
        ..Default::default()
    };
    settings.valid_for_ms = config.valid_for_ms.unwrap_or(settings.valid_for_ms);
    settings.events_per_second = config
        .events_per_second
        .unwrap_or(settings.events_per_second);
    settings.max_sessions = config.max_sessions.unwrap_or(settings.max_sessions);
    settings.lifetime_ms = config.lifetime_ms.unwrap_or(settings.lifetime_ms);
    if let Some(policy) = &mut settings.delegations {
        policy.represents_ms = config.represents_ms.unwrap_or(policy.represents_ms);
        policy.acts_for_ms = config.acts_for_ms.unwrap_or(policy.acts_for_ms);
        policy.reads_for_ms = config.reads_for_ms.unwrap_or(policy.reads_for_ms);
    }
    let acts_for_ms = settings.delegations.as_ref().map_or(0, |p| p.acts_for_ms);

    let mut auth = Auth::from_file(&seed, &public, settings)?;
    auth.dev_reload = config.dev_reload || options.dev_reload;
    if config.server.is_some_and(|id| id != auth.identity()) {
        return Err("Deployment signer does not match server DID".into());
    }
    config.dev_origins.extend(options.dev_origins);
    if !config.dev_origins.is_empty() && !listen.ip().is_loopback() {
        return Err("Development origins require a loopback listener".into());
    }
    let auth = auth
        .with_dev_origins(config.dev_origins)?
        .with_host_origins(config.host_origins)?;
    if let Some(mode) = options.compile_mode {
        config.compile.mode = mode;
    }
    config.compile.executable = location(base, "COMPILE_EXECUTABLE", config.compile.executable);
    let spaces = data.join("spaces");
    if data.starts_with(&public) || spaces.is_symlink() || public.starts_with(&spaces) {
        return Err("Space files must be private".into());
    }
    let mut policy = match config.creation {
        Some(policy) => policy,
        None => {
            let file = location(base, "CREATION_FILE", config.creation_file)
                .unwrap_or_else(|| data.join("creation.json"));
            serde_json::from_slice(&fs::read(file)?)?
        }
    };
    policy.network = options.network;
    policy.composition = crate::directory::CompositionPolicy {
        release_by_gesture: config.release_by_gesture,
        skip_for_integrity: config.skip_for_integrity,
    };
    if config.sinks.is_some() && config.services.is_empty() {
        eprintln!(
            "The field \"sinks\" of the configuration only identifies stored answers. Use \"services\"."
        );
    }
    let mut services = services::registry(config.services, base, &public)?;
    services.limit_daily(config.daily_limits);
    services.set_answers(crate::connectors::answers::Answers::open(
        &data,
        config.sinks,
    )?);
    let services = Arc::new(services);
    let shutdown = shutdown_signal()?;
    let reload = reload_features(path, auth.sessions())?;
    let signer = auth.deployment.key.clone();
    let directory = tokio::task::spawn_blocking(move || {
        // Reserve the deployment's own space without consuming a creator grant.
        let limit = policy
            .creators
            .entry(signer.did().to_string())
            .or_insert(policy.default.unwrap_or_default());
        *limit = limit.saturating_add(1);
        let directory = Directory::with_effects(&spaces, policy, services)?;
        crate::directory::system::publish(&directory, &signer)?;
        HostResult::Ok(directory)
    })
    .await??;
    let auth = auth.with_system_patterns();
    #[cfg(feature = "embed-assets")]
    if embedded {
        http::publish_embedded(&public)?;
    }
    let listener = TcpListener::bind(listen).await?;
    let address = listener.local_addr()?;
    let identity = auth.identity().to_owned();
    http::serve(
        listener,
        public,
        auth,
        directory,
        config.compile,
        async move {
            let (stop, stopped) = oneshot::channel();
            if let Some(sender) = ready {
                let _ = sender.send(Ready {
                    address,
                    identity,
                    acts_for_ms,
                    stop,
                });
            }
            tokio::select! { _=shutdown=>{}, _=reload=>{}, _=stopped=>{} }
        },
    )
    .await
}

#[cfg(unix)]
fn reload_features(path: PathBuf, sessions: Sessions) -> std::io::Result<impl Future<Output = ()>> {
    use signal::unix::{SignalKind, signal};
    let mut hup = signal(SignalKind::hangup())?;
    Ok(async move {
        while hup.recv().await.is_some() {
            match Config::read(&path) {
                Ok(config) => sessions.set_features(config.features),
                Err(e) => crate::auth::log_error("Feature reload failed", e),
            }
        }
    })
}
#[cfg(not(unix))]
fn reload_features(_: PathBuf, _: Sessions) -> std::io::Result<impl Future<Output = ()>> {
    Ok(std::future::pending())
}

/// Registers both signals immediately, before the server polls the future.
#[cfg(unix)]
fn shutdown_signal() -> std::io::Result<impl Future<Output = ()>> {
    use signal::unix::{SignalKind, signal};

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {},
            _ = terminate.recv() => {},
        }
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> std::io::Result<impl Future<Output = ()>> {
    Ok(async {
        let _ = signal::ctrl_c().await;
    })
}

#[test]
fn directory_workers_scale_with_available_cpus_and_accept_bounded_overrides() {
    for (cpus, expected) in [
        (None, 8),
        (Some(2), 8),
        (Some(18), 18),
        (Some(32), 32),
        (Some(128), 32),
    ] {
        assert_eq!(worker_count(cpus, None).unwrap(), expected);
    }
    for count in [1, 4, 8, 32, 64, 128] {
        assert_eq!(worker_count(Some(16), Some(count)).unwrap(), count);
    }
    for count in [0, 129, usize::MAX] {
        assert!(worker_count(Some(16), Some(count)).is_err());
    }
}

/// A server starts with a configuration that was written before `services`.
#[test]
fn a_configuration_can_keep_its_sinks() {
    let read = |text| serde_json::from_str::<Config>(text);
    let config = read(r#"{"sinks":[{"space":"did:key:a","url":"http://127.0.0.1:1"}]}"#).unwrap();
    assert!(config.sinks.is_some() && config.services.is_empty());
    assert!(read(r#"{"sink":[]}"#).is_err());
}
