//! Loopback server for tests of the native signed client.

use commonfabric_core_client::{Client, ClientConfig, Credentials, Journal};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_server::{
    HostResult,
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    directory::CreationPolicy,
    http::serve_directory,
    lifecycle::SessionConfig,
};
use std::{fs, net::SocketAddr, path::Path, sync::Arc};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

pub(super) fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

pub(super) struct Server {
    pub(super) addr: SocketAddr,
    deployment: u8,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
}

impl Server {
    pub(super) async fn start(dir: &Path, addr: Option<SocketAddr>, deployment: u8) -> Self {
        Self::start_with(dir, addr, deployment, Default::default(), false).await
    }

    /// Starts a server that records who wrote a delegate's events.
    pub(super) async fn recording(dir: &Path, addr: Option<SocketAddr>, deployment: u8) -> Self {
        Self::start_with(dir, addr, deployment, Default::default(), true).await
    }

    /// Like [`Server::start`], except that the sessions take `config`, and
    /// the server records who wrote a delegate's events when `delegates` is
    /// set.
    pub(super) async fn start_with(
        dir: &Path,
        addr: Option<SocketAddr>,
        deployment: u8,
        config: SessionConfig,
        delegates: bool,
    ) -> Self {
        let public = dir.join("public");
        fs::create_dir_all(&public).unwrap();
        let listener = TcpListener::bind(addr.unwrap_or(([127, 0, 0, 1], 0).into()))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            Auth::new(key(deployment), config).unwrap(),
            dir.join("spaces"),
            CreationPolicy {
                creators: [(key(1).did().to_string(), 2), (key(2).did().to_string(), 1)].into(),
                max_file_bytes: 300_000,
                max_pending_file_bytes: 500_000,
                upload_lifetime_ms: 60_000,
                record_delegate_authors: delegates,
                trusted_fetchers: [key(1).did().to_string()].into(),
                ..Default::default()
            },
            CompileConfig {
                mode: CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            addr,
            deployment,
            stop,
            task,
        }
    }

    pub(super) async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }

    pub(super) async fn connect(&self, journal: Journal, signer: u8) -> Client {
        self.connect_with(journal, signer, ClientConfig::default())
            .await
    }

    pub(super) async fn connect_with(
        &self,
        journal: Journal,
        signer: u8,
        config: ClientConfig,
    ) -> Client {
        Client::connect_with_config(
            &format!("ws://{}", self.addr),
            credentials(signer, self.deployment),
            journal,
            None,
            config,
        )
        .await
        .unwrap()
    }
}

/// The credentials of `signer` for the server whose key is `deployment`.
pub(super) fn credentials(signer: u8, deployment: u8) -> Arc<Credentials> {
    Arc::new(Credentials {
        signer: key(signer),
        chain: vec![],
        scope: None,
        deployment: Some(key(deployment).did().clone()),
    })
}
