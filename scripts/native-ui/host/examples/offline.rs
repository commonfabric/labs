//! Restart an opted-in reader against a disposable public reading list.
//! A different transport address with the same pinned deployment simulates
//! a disconnected launch without touching the live session file.
use commonfabric_core_client::random;
use fabric_ui_host::Session;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn single(session: &Session, request: Value) -> Value {
    session
        .request(request)
        .unwrap()
        .receive()
        .expect("missing reply")
}

// Only the text and layout survive. An embedded browser and every control
// require a new live delivery after restart.
fn inert(node: &mut Value) {
    node["action"] = json!("");
    node.as_object_mut().unwrap().remove("web");
    for child in node["children"].as_array_mut().unwrap() {
        inert(child);
    }
}

fn surface(session: &Session, status: &str) -> Value {
    let view = session.surface("topics", "android").unwrap();
    let frame = view
        .frames
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert_eq!(frame["status"], status);
    assert_eq!(frame["root"]["kind"], "android-column");
    frame["root"].clone()
}

fn main() {
    let dir = Path::new("..");
    // Demo.command owns the enclosing temporary directory and removes it
    // even if this child times out.
    let private = dir.join(hex::encode(random::<16>().unwrap()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&private).unwrap();
    let file = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap()
    };
    let online = file("session.json");
    let mut disconnected = online.clone();
    // Reserve an endpoint that never completes a server handshake.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    disconnected["CF_SERVER"] = json!(format!("ws://{}", silent.local_addr().unwrap()));
    let key = random::<32>().unwrap();
    let open = |config: &Value| {
        fs::write(
            private.join("session.json"),
            serde_json::to_vec(config).unwrap(),
        )
        .unwrap();
        Session::with_replica(&private, key).unwrap()
    };
    let pin = "topics-android.json";
    fs::copy(dir.join(pin), private.join(pin)).unwrap();
    let session = open(&online);
    let mut expected = surface(&session, "current");
    inert(&mut expected);
    let catalog = file("catalog.json");
    let interface = single(
        &session,
        json!({"op":"describe","address":catalog["sources"]["reading"]}),
    );
    let address = |name: &str| {
        interface["exports"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .unwrap()["address"]
            .clone()
    };
    let items = address("items");
    let add = address("add");
    let first = single(&session, json!({"op":"read","address":items}));
    assert_eq!(first["status"], "current");
    let lock = file("studio-routes.json")["lock"].clone();
    assert_eq!(
        single(&session, json!({"op":"prepare","address":lock}))["status"],
        "withdrawn"
    );
    assert_eq!(
        single(&session, json!({"op":"prepare","address":add}))["status"],
        "prepared"
    );
    session.flush_replica().unwrap();
    drop(session);
    let offline = open(&disconnected);
    let description = offline
        .stored_server(online["CF_SERVER"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(description.body["identity"], online["CF_DEPLOYMENT"]);
    assert!(
        offline
            .stored_server(disconnected["CF_SERVER"].as_str().unwrap())
            .unwrap()
            .is_none()
    );
    assert_eq!(surface(&offline, "stored"), expected);
    let follow = json!({"op":"follow","address":items});
    let stored = single(&offline, follow.clone());
    assert_eq!(stored["status"], "stored");
    assert_eq!(stored["rows"], first["rows"]);
    assert_eq!(stored["existence"], first["existence"]);
    assert_eq!(
        single(&offline, json!({"op":"queue","address":lock,"args":{}}))["status"],
        "withdrawn"
    );
    let listener = open(&disconnected);
    let notice = listener.request(json!({"op":"follow-queued"})).unwrap();
    let empty = json!({"status":"current","calls":[]});
    assert_eq!(notice.receive(), Some(empty.clone()));
    let waiting = single(
        &offline,
        json!({"op":"queue","address":add,"args":{"title":"A queued book"}}),
    );
    assert_eq!(waiting["status"], "waiting");
    let queued = single(&offline, json!({"op":"queued"}));
    assert_eq!(queued["calls"][0]["event"], waiting["event"]);
    assert_eq!(queued["calls"][0]["status"], "waiting");
    assert_eq!(notice.receive(), Some(queued));
    drop(offline);
    let live = open(&online);
    let changes = live.request(follow).unwrap();
    loop {
        let page = changes.receive().unwrap();
        if page["status"] == "stored" {
            continue;
        }
        assert_eq!(page["status"], "current");
        if page["rows"] != first["rows"] {
            assert_eq!(
                page["rows"].as_array().unwrap().len(),
                first["rows"].as_array().unwrap().len() + 1
            );
            assert!(page["rows"].to_string().contains("A queued book"));
            break;
        }
    }
    changes.cancel();
    loop {
        let snapshot = notice.receive().unwrap();
        if snapshot == empty {
            break;
        }
        assert_eq!(snapshot["calls"][0]["event"], waiting["event"]);
        assert_eq!(snapshot["calls"][0]["status"], "uncertain");
    }
    println!("Disconnected observer saw the waiting event and the list return to empty");
    let result = single(
        &live,
        json!({"op":"outcome","address":add,"args":{"event":waiting["event"]}}),
    );
    assert_eq!(result["status"], "committed");
    live.flush_replica().unwrap();
    drop(changes);
    drop(live);
    let pending = open(&disconnected);
    let last = single(
        &pending,
        json!({"op":"queue","address":add,"args":{"title":"Discard me"}}),
    );
    assert_eq!(last["status"], "waiting");
    drop(pending);
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    unused.set_nonblocking(true).unwrap();
    let mut cleanup = online.clone();
    cleanup["CF_SERVER"] = json!(format!("ws://{}", unused.local_addr().unwrap()));
    fs::write(
        private.join("session.json"),
        serde_json::to_vec(&cleanup).unwrap(),
    )
    .unwrap();
    Session::erase_local(&private, key).unwrap();
    assert_eq!(notice.receive(), Some(json!({"status":"withdrawn"})));
    assert!(notice.receive().is_none());
    drop(notice);
    drop(listener);
    let next = open(&disconnected);
    assert_eq!(single(&next, json!({"op":"queued"}))["calls"], json!([]));
    assert_eq!(
        unused.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    next.forget_replica().unwrap();

    // Sign out through a second connection while an idle native surface and
    // a headless follow still hold a live lease. No server update is needed.
    let observer = open(&online);
    let view = observer.surface("topics", "android").unwrap();
    let timeout = std::time::Duration::from_secs(10);
    assert_eq!(
        view.frames.recv_timeout(timeout).unwrap()["status"],
        "current"
    );
    let feed = observer
        .request(json!({"op":"follow","address":items}))
        .unwrap();
    assert_eq!(feed.receive().unwrap()["status"], "current");
    let peer = open(&disconnected);
    peer.forget_replica().unwrap();
    // Reuse the key immediately to exercise a new login in the same file.
    let fresh = open(&online);
    assert!(matches!(
        view.frames.recv_timeout(timeout),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
    assert_eq!(feed.receive().unwrap()["status"], "withdrawn");
    assert!(feed.receive().is_none());
    assert!(
        observer
            .request(json!({"op":"read","address":items}))
            .is_err()
    );
    assert!(observer.surface("topics", "android").is_err());
    assert!(peer.request(json!({"op":"queued"})).is_err());
    assert_eq!(
        single(&fresh, json!({"op":"read","address":items}))["status"],
        "current"
    );
    fresh.forget_replica().unwrap();
    println!(
        "Sibling sign-out closed idle native and headless views without ending the next login"
    );
    println!(
        "Offline restart, inert Topics screen, stored labels, denied lock, queued book and confirmed event identity passed"
    );
}
