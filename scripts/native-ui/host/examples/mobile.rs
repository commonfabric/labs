//! Drive the installed mobile presentations on the disposable verification fixture.
use fabric_ui_host::{Session, Stream};
use serde_json::Value;
use std::{path::Path, time::Duration};

fn frame(stream: &Stream) -> Value {
    stream
        .frames
        .recv_timeout(Duration::from_secs(20))
        .expect("Expected a frame")["root"]
        .take()
}

fn find(node: &Value, kind: &str, text: &str) -> Option<Value> {
    if node["kind"] == kind && node["text"].as_str()?.contains(text) {
        return Some(node.clone());
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| find(child, kind, text))
}

fn main() {
    let session = Session::open(Path::new("..")).unwrap();
    let widget = session.surface("card", "widget").unwrap();
    let first = frame(&widget);
    let row = find(&first, "widget-link", "Reading on a train").unwrap();
    assert_eq!(row["action"], "");
    let id = row["value"].as_u64().unwrap();
    let android = session.surface_at("topics", "android", id).unwrap();
    let page = frame(&android);
    assert!(find(&page, "android-title", "Reading on a train").is_some());
    let field = find(&page, "android-input", "").unwrap();
    android.send(&field, "Signed mobile test 🪴").unwrap();
    assert!(find(&frame(&android), "android-text", "Signed mobile test 🪴").is_some());
    let updated = find(&frame(&widget), "widget-link", "Reading on a train").unwrap();
    assert_eq!(
        updated["size"].as_u64(),
        Some(row["size"].as_u64().unwrap() + 1)
    );
    let light = session.surface("mobile", "android").unwrap();
    let page = frame(&light);
    let stale = find(&page, "trusted-android-button", "Lock").unwrap();
    light
        .send(&find(&page, "android-button", "High").unwrap(), "")
        .unwrap();
    let lock = find(&frame(&light), "trusted-android-button", "Lock").unwrap();
    assert_ne!(lock["action"], stale["action"]);
    assert!(lock["style"].as_str().unwrap().contains("90%"));
    light.confirm(&stale, "LockLight").unwrap();
    assert!(matches!(
        light.frames.recv_timeout(Duration::from_millis(500)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(light.send(&lock, "").is_err());
    assert!(light.confirm(&lock, "OtherUI").is_err());
    assert_eq!(lock["reviewAction"], "Lock");
    light.confirm(&lock, "LockLight").unwrap();
    let locked = find(&frame(&light), "trusted-android-button", "").unwrap();
    assert_eq!(locked["action"], "");
    assert!(locked["style"].as_str().unwrap().contains("Locked at 90%"));
    println!("Mobile selection, signed reply, widget invalidation and reviewed lock passed");
}
