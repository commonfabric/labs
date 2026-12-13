//! Installation bindings and loopback server shared by compiled source tests.

use std::{fs, path::Path};

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_server::{auth::Auth, http::serve_multi};
use tokio::{net::TcpListener, sync::oneshot};

pub fn singleton_inputs(lock: &PlanLock) -> Vec<[u32; 3]> {
    // Bind both the value and state inputs of each singleton from the
    // compiler's lock. The collection relations have their own row keys.
    let mut inputs = Vec::new();
    for (name, &relation) in &lock.relations.active {
        if let Some((pattern, _)) = name.split_once('/')
            && !pattern.contains('.')
        {
            for (name, &field) in &lock.fields[&relation].active {
                for kind in ["input", "state"] {
                    let input = lock.exports.active[&format!("{kind}:{pattern}.{name}")];
                    inputs.push([input, relation, field]);
                }
            }
        }
    }
    inputs
}

pub async fn serve(
    root: &Path,
    config: serde_json::Value,
    auth: Auth,
) -> (
    std::net::SocketAddr,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
) {
    serve_linked(root, config, auth, None).await
}

pub async fn serve_linked(
    root: &Path,
    config: serde_json::Value,
    auth: Auth,
    link: Option<commonfabric_core_server::config::RootLink>,
) -> (
    std::net::SocketAddr,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
) {
    let public = root.join("public");
    fs::create_dir_all(&public).unwrap();
    let mut config: commonfabric_core_server::config::MultiConfig =
        serde_json::from_value(config).unwrap();
    config.home_link = link;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve_multi(listener, public, auth, config, async {
        let _ = done.await;
    }));
    (addr, stop, task)
}
