//! A principal can use both deployments. Each listener owns its token registry.
#![cfg(all(unix, not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader},
    net::SocketAddr,
    process::{Child, Command, Stdio},
};

struct Server {
    child: Child,
    addr: SocketAddr,
    _root: tempfile::TempDir,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Server {
    fn start(seed: u8) -> Self {
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        let public = data.join("public");
        fs::create_dir(&public).unwrap();
        let file = data.join("server.json");
        let signer = data.join("deployment.seed");
        fs::write(&signer, [seed; 32]).unwrap();
        fs::write(
            &file,
            json!({"listen":"127.0.0.1:0","static_dir":public,"data_dir":data}).to_string(),
        )
        .unwrap();
        fs::write(data.join("creation.json"), r#"{"creators":{}}"#).unwrap();
        installed::synthetic(data, 1, &fixture::fixture());
        let mut child = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .arg(file)
            .env("CF_ROW_SIGNING_SEED_FILE", signer)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let addr = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("{line}"))
            .parse()
            .unwrap();
        Self {
            child,
            addr,
            _root: root,
        }
    }
    fn stop(mut self) {
        assert!(
            Command::new("kill")
                .args(["-TERM", &self.child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn accepts_sigterm_as_soon_as_the_server_announces_its_address() {
    Server::start(99).stop();
}

#[tokio::test]
async fn sessions_are_local_to_each_signed_directory() {
    let a = Server::start(98);
    let b = Server::start(99);
    let (_sa, ta) = socket::open_engine(format!("ws://{}/ws", a.addr), 1).await;
    let (_sb, tb) = socket::open_engine(format!("ws://{}/ws", b.addr), 1).await;
    let path = format!("{}/api/bootstrap", installed::prefix(1));
    for (addr, local, remote) in [(a.addr, ta, tb), (b.addr, tb, ta)] {
        assert_eq!(
            socket::get_with_bearer(addr, &path, Some(&socket::hex(&local)))
                .await
                .0,
            200
        );
        assert_eq!(
            socket::get_with_bearer(addr, &path, Some(&socket::hex(&remote)))
                .await
                .0,
            401
        );
    }
    a.stop();
    b.stop();
}
