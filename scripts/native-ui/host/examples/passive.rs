//! Exercise the WebView bridge over a real lease, then restart without a server.
use commonfabric_core_client::random;
use fabric_ui_host::{Session, WebView};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn receive(mut view: WebView, expected: &str) -> (WebView, Value) {
    let (send, result) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let message = view.next();
        let _ = send.send((view, message));
    });
    let (view, message) = result
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|err| panic!("Waiting for {expected}: {err}"));
    let message = message.unwrap_or_else(|| panic!("Web view closed before {expected}"));
    assert_eq!(message["kind"], expected);
    (view, message)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base = args.next().unwrap();
    let address = args.next().unwrap();
    let dir = Path::new(&base);
    let private = dir.join(hex::encode(random::<16>().unwrap()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&private).unwrap();
    let mut config: Value =
        serde_json::from_slice(&fs::read(dir.join("session.json")).unwrap()).unwrap();
    let key = random::<32>().unwrap();
    let open = |config: &Value| {
        fs::write(
            private.join("session.json"),
            serde_json::to_vec(config).unwrap(),
        )
        .unwrap();
        let session = Session::with_replica(&private, key).unwrap();
        let view = session.web(&address).unwrap();
        view.report(json!({"kind":"ready", "visible":true}))
            .unwrap();
        (session, view)
    };
    let (online, live) = open(&config);
    let (live, _) = receive(live, "configure");
    let (live, paint) = receive(live, "changes");
    live.report(json!({"kind":"applied","seq":paint["seq"]}))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !online.has_stored_web(&address).unwrap() {
        assert!(Instant::now() < deadline, "Missing passive view");
        std::thread::sleep(Duration::from_millis(20));
        online.flush_replica().unwrap();
    }
    drop(live);
    drop(online);

    // The deployment stays pinned but the new endpoint cannot answer.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    config["CF_SERVER"] = json!(format!("ws://{}", silent.local_addr().unwrap()));
    let (offline, page) = open(&config);
    let (page, stored) = receive(page, "stored");
    assert_eq!(stored.as_object().unwrap().len(), 3);
    assert_eq!(
        stored["text"].as_str().unwrap().trim(),
        "Bulletin\nWelcome aboard"
    );
    assert!(stored["expires"].is_u64());
    offline.forget_replica().unwrap();
    receive(page, "reset");
    println!("WebView public text, offline restart and withdrawal passed");
}
