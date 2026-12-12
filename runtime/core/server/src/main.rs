//! Runs a single compiled-row space with operator-configured public assets.

#![forbid(unsafe_code)]

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::{env, fs, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

    use commonfabric_core_server::{
        HostResult,
        auth::{Auth, parse_did, random_key},
        http::{HttpConfig, PlanAssets, serve},
        protocol::{EventMessage, FirstMessage, Refusal, SubscribeMessage, WindowMessage},
        queue::{
            AdmittedRequest, BatchDelivery, CoreRead, FrameDelivery, Limits, Space, SpaceConfig,
            SpaceCore, SpaceResources, ViewReply,
        },
        session::ActingSession,
    };
    use commonfabric_core_store::{binding::Store, events::EventTarget};
    use serde::Deserialize;
    use tokio::{net::TcpListener, signal};

    const USAGE: &str = "Usage: commonfabric-row-server [--dev-principals COUNT] CONFIG.json";

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        #[serde(default = "local_address")]
        listen: SocketAddr,
        database: PathBuf,
        static_dir: PathBuf,
        space: String,
        server: Option<String>,
        #[serde(default)]
        principals: Vec<String>,
        #[serde(default)]
        plans: Vec<PathBuf>,
        #[serde(default)]
        limits: Limits,
    }

    fn local_address() -> SocketAddr {
        ([127, 0, 0, 1], 8090).into()
    }

    // The standalone asset host refuses actions until an execution adapter is
    // linked. Embedded hosts supply the same worker with their SpaceCore.
    struct AssetCore(Arc<PlanAssets>);

    impl SpaceCore for AssetCore {
        fn open(&mut self, store: &mut Store) -> HostResult<()> {
            self.0.install(store)
        }

        fn target(&mut self, _event: &EventMessage) -> Option<EventTarget> {
            None
        }

        fn subscribe(
            &mut self,
            _: CoreRead<'_, '_>,
            _: ActingSession,
            _: SubscribeMessage,
        ) -> HostResult<ViewReply<FirstMessage>> {
            Ok(ViewReply::Refusal(Refusal::Refused))
        }

        fn window(
            &mut self,
            _: CoreRead<'_, '_>,
            _: ActingSession,
            _: WindowMessage,
        ) -> HostResult<ViewReply<FrameDelivery>> {
            Ok(ViewReply::Refusal(Refusal::Refused))
        }

        fn unsubscribe(&mut self, _: CoreRead<'_, '_>, _: ActingSession, _: u32) {}

        fn batch(
            &mut self,
            _: SpaceResources<'_, '_>,
            _: &[AdmittedRequest],
        ) -> HostResult<BatchDelivery> {
            Err("The execution adapter is unavailable".into())
        }
    }

    pub async fn run() -> HostResult<()> {
        let mut args = env::args_os().skip(1);
        let mut config = None;
        let mut dev = None;
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--help" | "-h") => {
                    println!("{USAGE}");
                    return Ok(());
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
                Some(flag) if flag.starts_with('-') => return Err(USAGE.into()),
                _ if config.is_none() => config = Some(PathBuf::from(arg)),
                _ => return Err(USAGE.into()),
            }
        }
        let config: Config = serde_json::from_slice(&fs::read(config.ok_or(USAGE)?)?)?;
        let dev = dev.unwrap_or_default();
        if dev > 0 && !config.listen.ip().is_loopback() {
            return Err("Development principals require a loopback listener".into());
        }
        let server = match config.server {
            Some(server) => parse_did(&server).ok_or("Invalid server did:key")?,
            None if dev > 0 => random_key().map_err(std::io::Error::other)?.verifying_key(),
            None => return Err("A server did:key is required".into()),
        };
        let principals = config
            .principals
            .iter()
            .map(|value| parse_did(value).ok_or("Invalid principal did:key"))
            .collect::<Result<Vec<_>, _>>()?;
        if principals.is_empty() && dev == 0 {
            return Err("Configure at least one authorized principal".into());
        }
        let auth = Auth::new(server, principals, dev, Duration::from_secs(30), 1_024)
            .map_err(std::io::Error::other)?;
        let space_id = config
            .space
            .as_bytes()
            .chunks(2)
            .map(|pair| {
                let part = std::str::from_utf8(pair).ok()?;
                (part.len() == 2
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                .then(|| u8::from_str_radix(part, 16).ok())
                .flatten()
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("The space identifier must be lowercase hex")?;
        let static_dir = config.static_dir.canonicalize()?;
        let plans = Arc::new(PlanAssets::load(&config.plans)?);
        let listener = TcpListener::bind(config.listen).await?;
        let space = Space::start(
            SpaceConfig {
                id: space_id,
                database: config.database,
                limits: config.limits,
            },
            AssetCore(plans.clone()),
        )?;
        eprintln!(
            "Compiled-row asset host listening on {}",
            listener.local_addr()?
        );
        if dev > 0 {
            eprintln!("Local development signing enabled for {dev} principals");
        }
        serve(
            listener,
            HttpConfig {
                static_dir,
                plans,
                auth,
            },
            space,
            shutdown(),
        )
        .await
    }

    #[cfg(unix)]
    async fn shutdown() {
        let mut terminate = signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("register SIGTERM handler");
        tokio::select! {
            _ = signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
    }

    #[cfg(not(unix))]
    async fn shutdown() {
        let _ = signal::ctrl_c().await;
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
