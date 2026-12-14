//! Runs compiled-row spaces with operator-configured public assets.

#![forbid(unsafe_code)]

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use commonfabric_core_server::{
        HostResult,
        auth::Auth,
        compile::{CompileConfig, CompileMode},
        directory::{CreationPolicy, Directory},
        http::serve,
        lifecycle::{Features, SessionConfig, Sessions},
    };
    use serde::Deserialize;
    use std::{env, fs, net::SocketAddr, path::PathBuf};
    use tokio::{net::TcpListener, signal};

    const USAGE: &str = "Usage: commonfabric-row-server [--compile-mode isolated|in-process] [--dev-origin ORIGIN]... CONFIG.json";

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        #[serde(default = "local_address")]
        listen: SocketAddr,
        static_dir: PathBuf,
        data_dir: PathBuf,
        server: Option<String>,
        max_sessions: Option<u32>,
        lifetime_ms: Option<u64>,
        represents_ms: Option<u64>,
        acts_for_ms: Option<u64>,
        reads_for_ms: Option<u64>,
        #[serde(default)]
        dev_origins: Vec<String>,
        #[serde(default)]
        compile: CompileConfig,
        #[serde(default)]
        features: Features,
    }

    impl Config {
        fn read(path: &std::path::Path) -> HostResult<Self> {
            let config: Self = serde_json::from_slice(&fs::read(path)?)?;
            config.features.validate()?;
            Ok(config)
        }
    }

    fn local_address() -> SocketAddr {
        ([127, 0, 0, 1], 8090).into()
    }

    pub async fn run() -> HostResult<()> {
        let mut args = env::args_os().skip(1);
        let mut config = None;
        let mut compile_mode = None;

        let mut dev_origins = Vec::new();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--help" | "-h") => {
                    println!("{USAGE}");
                    return Ok(());
                }
                Some("--compile-mode") if compile_mode.is_none() => {
                    compile_mode = Some(match args.next().as_deref().and_then(|v| v.to_str()) {
                        Some("isolated") => CompileMode::Isolated,
                        Some("in-process") => CompileMode::InProcess,
                        _ => return Err(USAGE.into()),
                    });
                }
                Some("--dev-origin") => {
                    let origin = args
                        .next()
                        .and_then(|arg| arg.into_string().ok())
                        .filter(|arg| !arg.starts_with('-'))
                        .ok_or("--dev-origin requires an HTTP or HTTPS origin")?;
                    dev_origins.push(origin);
                }
                Some(flag) if flag.starts_with('-') => return Err(USAGE.into()),
                _ if config.is_none() => config = Some(PathBuf::from(arg)),
                _ => return Err(USAGE.into()),
            }
        }
        let path = config.ok_or(USAGE)?;
        let mut config = Config::read(&path)?;
        let public = config.static_dir.canonicalize()?;
        let mut settings = SessionConfig {
            authority: env::var("CF_ROW_AUTHORITY").ok(),
            features: config.features,
            ..Default::default()
        };
        settings.max_sessions = config.max_sessions.unwrap_or(settings.max_sessions);
        settings.lifetime_ms = config.lifetime_ms.unwrap_or(settings.lifetime_ms);
        if let Some(policy) = &mut settings.delegations {
            policy.represents_ms = config.represents_ms.unwrap_or(policy.represents_ms);
            policy.acts_for_ms = config.acts_for_ms.unwrap_or(policy.acts_for_ms);
            policy.reads_for_ms = config.reads_for_ms.unwrap_or(policy.reads_for_ms);
        }
        let auth = Auth::provision(&public, settings)?;
        if config.server.is_some_and(|id| id != auth.identity()) {
            return Err("Deployment signer does not match server DID".into());
        }
        config.dev_origins.extend(dev_origins);
        if !config.dev_origins.is_empty() && !config.listen.ip().is_loopback() {
            return Err("Development origins require a loopback listener".into());
        }
        let auth = auth.with_dev_origins(config.dev_origins)?;
        if let Some(mode) = compile_mode {
            config.compile.mode = mode;
        }
        let data = config.data_dir.canonicalize()?;
        let spaces = data.join("spaces");
        if data.starts_with(&public) || spaces.is_symlink() || public.starts_with(&spaces) {
            return Err("Space files must be private".into());
        }
        let policy: CreationPolicy =
            serde_json::from_slice(&fs::read(data.join("creation.json"))?)?;
        let shutdown = shutdown_signal()?;
        let reload = reload_features(path, auth.sessions())?;
        let directory =
            tokio::task::spawn_blocking(move || Directory::open(&spaces, policy)).await??;
        let listener = TcpListener::bind(config.listen).await?;
        serve(
            listener,
            public,
            auth,
            directory,
            config.compile,
            async move {
                tokio::select! { _=shutdown=>{}, _=reload=>{} }
            },
        )
        .await
    }

    #[cfg(unix)]
    fn reload_features(
        path: PathBuf,
        sessions: Sessions,
    ) -> std::io::Result<impl Future<Output = ()>> {
        use signal::unix::{SignalKind, signal};
        let mut hup = signal(SignalKind::hangup())?;
        Ok(async move {
            while hup.recv().await.is_some() {
                match Config::read(&path) {
                    Ok(config) => sessions.set_features(config.features),
                    Err(e) => eprintln!("Feature reload failed: {e}"),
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
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main]
async fn main() -> std::process::ExitCode {
    match native::run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
