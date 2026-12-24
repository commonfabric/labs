#![cfg(not(target_arch = "wasm32"))]

mod dialog;
mod figures;
mod generate;
mod peer;
mod space;

use std::{env, fs, net::SocketAddr, path::Path, process::Command, time::Duration};

use commonfabric_core_server::connectors::{http::HttpConfig, model::ModelConnector};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use space::{LIMIT, SINK};

const INTERRUPTED: i32 = 71;

async fn worker(addr: SocketAddr, root: &Path) {
    assert!(addr.ip().is_loopback());
    let mut connector = ModelConnector::new(
        HttpConfig {
            name: "model".into(),
            sink_id: SINK,
            url: format!("http://{addr}/model").parse().unwrap(),
            headers: Default::default(),
            idempotency_header: "idempotency-key".parse().unwrap(),
            timeout: Duration::from_secs(30),
            max_response_bytes: LIMIT,
        },
        vec!["small".into()],
        None,
    )
    .unwrap();
    let mut approved = vec![];
    let dialog = dialog::run(root, &mut connector, &mut approved).await;
    let title = generate::run(root, &mut connector, &mut approved).await;
    let report = json!({"dialog": dialog, "generateObject": title, "approved": approved});
    fs::write(root.join("report.json"), report.to_string()).unwrap();
}

async fn measure() {
    // The peer retains its idempotency table while the writer process
    // exits without closing SQLite or draining its connector channel.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut peer = peer::Model::default();
    for expected in [INTERRUPTED, 0] {
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .args(["--exact", "effects", "--nocapture"])
            .env(
                "EFFECTS_WORKLOAD_PEER",
                listener.local_addr().unwrap().to_string(),
            )
            .env("EFFECTS_WORKLOAD_SPACE", dir.path());
        let mut child = tokio::task::spawn_blocking(move || command.output().unwrap());
        loop {
            tokio::select! {
                output = &mut child => {
                    let output = output.unwrap();
                    assert_eq!(output.status.code(), Some(expected), "{}\n{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr));
                    break;
                }
                connection = listener.accept() => peer.serve(connection.unwrap().0).await,
            }
        }
    }
    let mut report: Value =
        serde_json::from_slice(&fs::read(dir.path().join("report.json")).unwrap()).unwrap();
    let ids = report.as_object_mut().unwrap().remove("approved").unwrap();
    report["sink"] = peer.figures(serde_json::from_value(ids).unwrap());
    report["measurement"] = json!({
        "ttfc_ms": "dispatch to first authorized BrowserCore SetHole",
        "durable_response_batches": "durable sequencer batch delta",
        "commits_per_response": "space writer after dispatch through receive, including outbox reopen, excluding sidecar",
    });
    let single = ["stream", "restart"]
        .iter()
        .all(|key| report["dialog"][key]["commits_per_response"] == 1);
    report["single_sqlite_commit"] = json!(single);
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[test]
fn effects() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    if let Ok(addr) = env::var("EFFECTS_WORKLOAD_PEER") {
        let root = env::var_os("EFFECTS_WORKLOAD_SPACE").unwrap();
        runtime.block_on(worker(addr.parse().unwrap(), Path::new(&root)));
    } else {
        runtime.block_on(measure());
    }
}
