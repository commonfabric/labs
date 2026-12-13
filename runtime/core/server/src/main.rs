//! Runs compiled-row spaces with operator-configured public assets.

#![forbid(unsafe_code)]

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
#[path = "queue/connectors.rs"]
mod connectors;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::{env, fs, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

    use commonfabric_core_server::{
        HostResult,
        auth::{Auth, hex, parse_did, random_key, space_digest},
        compile::{CompileConfig, CompileMode},
        config::{MultiConfig, PeerConfig},
        exec_core::{Bootstrap, ExecSpaceCore},
        http::{HttpConfig, PlanAssets, serve_multi_with_compiler, serve_with_compiler},
        peers::host::Node,
        queue::{Limits, Space, SpaceConfig},
    };
    use serde::Deserialize;
    use tokio::{net::TcpListener, signal};

    const USAGE: &str = "Usage: commonfabric-row-server [--effects EFFECTS.json] [--compile-mode isolated|in-process] [--dev-principals COUNT] [--dev-origin ORIGIN]... [--peer-listen ADDR] [--peer DID=ADDR]... CONFIG.json";

    #[derive(Deserialize)]
    struct Config {
        #[serde(default = "local_address")]
        listen: SocketAddr,
        static_dir: PathBuf,
        server: Option<String>,
        #[serde(default)]
        principals: Vec<String>,
        #[serde(default)]
        dev_origins: Vec<String>,
        #[serde(default)]
        compile: CompileConfig,
        #[serde(default)]
        effects: Vec<super::connectors::Sink>,
        #[serde(default)]
        pattern_owners: std::collections::BTreeMap<String, String>,
        #[serde(flatten)]
        peers: PeerConfig,
        #[serde(flatten)]
        mode: Mode,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Mode {
        Single(Single),
        Multi(MultiConfig),
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Single {
        database: PathBuf,
        space: String,
        #[serde(default)]
        plans: Vec<PathBuf>,
        #[serde(default)]
        libraries: Vec<PathBuf>,
        #[serde(default)]
        limits: Limits,
        #[serde(default)]
        bootstrap: Bootstrap,
    }

    fn local_address() -> SocketAddr {
        ([127, 0, 0, 1], 8090).into()
    }

    pub async fn run() -> HostResult<()> {
        let mut args = env::args_os().skip(1);
        let mut config = None;
        let mut dev = None;
        let mut compile_mode = None;
        let mut effects = None;
        let mut dev_origins = Vec::new();
        let mut peer_listen = None;
        let mut peers = Vec::new();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--help" | "-h") => {
                    println!("{USAGE}");
                    return Ok(());
                }
                Some("--effects") if effects.is_none() => {
                    effects = Some(PathBuf::from(args.next().ok_or(USAGE)?));
                }
                Some("--compile-mode") if compile_mode.is_none() => {
                    compile_mode = Some(match args.next().as_deref().and_then(|v| v.to_str()) {
                        Some("isolated") => CompileMode::Isolated,
                        Some("in-process") => CompileMode::InProcess,
                        _ => return Err(USAGE.into()),
                    });
                }
                Some("--dev-principals") if dev.is_none() => {
                    let count: usize = args
                        .next()
                        .and_then(|arg| arg.into_string().ok())
                        .and_then(|count| count.parse().ok())
                        .filter(|count| (1..=64).contains(count))
                        .ok_or("--dev-principals requires a count from 1 to 64")?;
                    dev = Some(count);
                }
                Some("--peer-listen") if peer_listen.is_none() => {
                    let value = args
                        .next()
                        .and_then(|v| v.into_string().ok())
                        .ok_or(USAGE)?;
                    peer_listen = Some(value.parse()?);
                }
                Some("--peer") => {
                    let value = args
                        .next()
                        .and_then(|v| v.into_string().ok())
                        .ok_or(USAGE)?;
                    let (did, addr) = value.split_once('=').ok_or(USAGE)?;
                    peers.push((parse_did(did).ok_or("Invalid peer DID")?, addr.parse()?));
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
        let mut config: Config = serde_json::from_slice(&fs::read(&path)?)?;
        if let Some(mode) = compile_mode {
            config.compile.mode = mode;
        }
        if let Some(path) = &effects {
            if !config.effects.is_empty() {
                return Err("Supply effects in either the configuration or `--effects`".into());
            }
            config.effects = serde_json::from_slice(&fs::read(path)?)?;
        }
        let compile = config.compile;
        config.dev_origins.extend(dev_origins);
        let dev = dev.unwrap_or_default();
        if dev > 0 && !config.listen.ip().is_loopback() {
            return Err("Development principals require a loopback listener".into());
        }
        let server = match config.server {
            Some(server) => parse_did(&server).ok_or("Invalid server ML-DSA-65 DID")?,
            None if dev > 0 => random_key().map_err(std::io::Error::other)?.verifying_key(),
            None => return Err("A server ML-DSA-65 DID is required".into()),
        };
        let principals = config
            .principals
            .iter()
            .map(|value| parse_did(value).ok_or("Invalid principal ML-DSA-65 DID"))
            .collect::<Result<Vec<_>, _>>()?;
        if principals.is_empty() && dev == 0 {
            return Err("Configure at least one authorized principal".into());
        }
        let auth = Auth::new(server, principals, dev, Duration::from_secs(30), 1_024)
            .map_err(std::io::Error::other)?
            .with_dev_origins(config.dev_origins)?
            .with_pattern_owners(config.pattern_owners)?;
        let static_dir = config.static_dir.canonicalize()?;
        if config
            .effects
            .iter()
            .any(super::connectors::Sink::has_headers)
            && effects
                .as_ref()
                .unwrap_or(&path)
                .canonicalize()?
                .starts_with(&static_dir)
        {
            return Err("Keep connector headers outside the public asset directory".into());
        }
        let registry = super::connectors::registry(config.effects)?;
        // A supervisor can signal us as soon as either listener is visible.
        let shutdown = shutdown_signal()?;
        let listener = TcpListener::bind(config.listen).await?;
        if let Some(address) = peer_listen {
            config.peers.peer_listen = Some(address);
        }
        for (did, addr) in peers {
            config.peers = config.peers.with_peer(did, addr)?;
        }
        let (node, auth) = if config.peers.enabled() {
            let (node, auth) = Node::start(config.peers, &static_dir, auth).await?;
            if let Some(address) = node.address {
                eprintln!("Compiled-row peer listening on {address}");
            }
            (Some(node), auth)
        } else {
            (None, auth)
        };
        let result = async {
            let config = match config.mode {
                Mode::Multi(mut multi) => {
                    if let Some(registry) = registry {
                        multi.bind_effects(registry)?;
                    }
                    for entry in &mut multi.spaces {
                        entry.space_id =
                            hex(&space_digest(&entry.space_id).ok_or("Invalid space identifier")?);
                    }
                    eprintln!(
                        "Compiled-row server listening on {}",
                        listener.local_addr()?
                    );
                    if let Some(node) = &node {
                        node.multi(&mut multi)?;
                    }
                    return serve_multi_with_compiler(
                        listener, static_dir, auth, multi, compile, shutdown,
                    )
                    .await;
                }
                Mode::Single(single) => single,
            };
            let space_id = space_digest(&config.space)
                .ok_or("Expected a canonical space DID or a lowercase hex digest")?
                .to_vec();
            let plans = Arc::new(PlanAssets::with_libraries(
                &config.plans,
                &config.libraries,
            )?);
            let space = SpaceConfig {
                id: space_id,
                database: config.database,
                limits: config.limits,
            };
            let core = ExecSpaceCore::new(plans.clone(), auth.principals(), config.bootstrap);
            let space = match registry {
                Some(registry) => core.start_effect_admission(space, registry).await?,
                None => Space::start(space, core)?,
            };
            eprintln!(
                "Compiled-row server listening on {}",
                listener.local_addr()?
            );
            if let Some(node) = &node {
                node.single(&auth, &space).await?;
            }
            if dev > 0 {
                eprintln!("Local development signing enabled for {dev} principals");
            }
            serve_with_compiler(
                listener,
                HttpConfig {
                    static_dir,
                    plans,
                    auth,
                },
                space,
                compile,
                shutdown,
            )
            .await
        }
        .await;
        if let Some(node) = node {
            node.shutdown().await?;
        }
        result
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

    #[cfg(test)]
    mod tests {
        use super::Mode;

        #[test]
        fn single_mode_decodes_numeric_bootstrap_member_and_field_keys() {
            let config = serde_json::json!({
                "database": "space.sqlite",
                "space": "01".repeat(32),
                "bootstrap": {
                    "members": {"4294967295": {"collection": vec![7; 32], "order": 3}},
                    "rows": [{"relation": 5, "fields": {"17": "title", "2147483648": 42}}]
                }
            });
            let Mode::Single(single) = serde_json::from_str::<Mode>(&config.to_string()).unwrap()
            else {
                panic!("expected single-space configuration");
            };
            let bootstrap = single.bootstrap;
            assert_eq!(
                bootstrap.members.into_keys().collect::<Vec<_>>(),
                [u32::MAX]
            );
            assert_eq!(
                bootstrap.rows[0].fields.keys().copied().collect::<Vec<_>>(),
                [17u32, 2_147_483_648]
            );
        }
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
