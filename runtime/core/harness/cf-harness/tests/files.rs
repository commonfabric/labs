//! Files a caller puts in a session: their bytes follow the request as they
//! are, and an image of a prompt names one (AGENT-48, AGENT-50).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use harness_records::{
    Attachment, Call, Digest, PartContent, PromptPart, PromptRole, TurnStartParams,
};
use serde_json::json;
use support::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";

fn image(file: Attachment) -> PromptPart {
    PromptPart {
        role: PromptRole::Context,
        content: PartContent::Image(file),
        label: None,
        evidence: None,
    }
}

#[test]
fn a_prompt_image_names_a_file_the_caller_put_within_the_bounds() {
    let world = World::new(
        vec![says("A loaf."), says("A loaf.")],
        json!({"attachments":{"media_types":["image/png"],"max_bytes":32}}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    let start = |part: PromptPart| {
        Call::TurnStart(TurnStartParams {
            prompt_confidentiality: None,
            session: session.clone(),
            parts: vec![part],
            idempotency_key: None,
        })
    };
    // A type or a size outside the profile's bounds is refused, and the
    // connection goes on reading the requests that follow the bytes.
    for (media_type, bytes) in [("image/gif", PNG), ("image/png", &[0; 33][..])] {
        let refused = serving.client.put(&session, media_type, bytes).unwrap_err();
        assert_eq!(refused.class.as_str(), "invalid", "{media_type}");
    }
    // A prompt cannot name a file the session does not hold.
    let unheld = Attachment {
        digest: Digest::of(b"another picture"),
        media_type: "image/png".into(),
        bytes: PNG.len() as u64,
    };
    let refused = serving
        .client
        .request::<harness_records::TurnResult>(&start(image(unheld)))
        .unwrap_err();
    assert!(refused.message.contains("file.put"), "{}", refused.message);
    // A file put within the bounds is one a prompt may name.
    let put = serving.client.put(&session, "image/png", PNG).unwrap();
    assert_eq!(
        put.file,
        Attachment {
            digest: Digest::of(PNG),
            media_type: "image/png".into(),
            bytes: PNG.len() as u64,
        }
    );
    serving
        .client
        .request::<harness_records::TurnResult>(&start(image(put.file)))
        .unwrap();
    assert!(serving.end().success());
}

#[test]
fn what_follows_a_file_put_the_harness_cannot_read_is_never_a_request() {
    let world = World::new(
        vec![],
        json!({"attachments":{"media_types":["image/png"],"max_bytes":32}}),
    );
    let listening = world.listen();
    let mut owner = listening.connect("default");
    let session = owner.open(Some("files")).unwrap().session;
    // The bytes of a file put with parameters that do not decode, or with a
    // size above the bound, read as a request that would close the session.
    let smuggled =
        json!({"id":"smuggled","method":"session.close","params":{"session":session}}).to_string();
    let put = |id: serde_json::Value, bytes: serde_json::Value| {
        json!({"id":id,"method":"file.put","params":{"session":session,"media_type":"image/png","bytes":bytes}})
            .to_string()
    };
    for line in [
        put(json!("put"), json!(70.5)),
        put(
            json!("put"),
            json!(harness_binary::connection::FILE_BYTES + 1),
        ),
        // A line that is no request at all, since its identifier is a number.
        put(json!(1), json!(70)),
        // A line that does not parse, and whose method is escaped.
        format!(
            r#"{{"id":"esc","method":"\u0066ile.put","params":{{"session":"{}","media_type":"image/png","bytes":70}}}}}}"#,
            session.as_str()
        ),
        // A line that names its method twice.
        format!(
            r#"{{"id":"dup","method":"file.put","method":"session.list","params":{{"session":"{}","media_type":"image/png","bytes":70}}}}"#,
            session.as_str()
        ),
    ] {
        let mut client = listening.connect("default");
        client.connection.send_line(&line).unwrap();
        let reply = client
            .connection
            .until(LIMIT, |received| {
                received
                    .iter()
                    .find(|message| message.get("error").is_some())
                    .cloned()
            })
            .unwrap();
        assert_eq!(reply["error"]["class"], "invalid", "{reply}");
        let _ = client.connection.send_line(&smuggled);
        // The connection ended before it read them.
        assert!(
            client
                .connection
                .until(LIMIT, |received| {
                    received
                        .iter()
                        .find(|message| message["id"] == "smuggled")
                        .cloned()
                })
                .is_none()
        );
    }
    assert_eq!(
        owner.get(&session).unwrap().status,
        harness_records::SessionStatus::Open
    );
    // A line that is no request and names no `file.put` is refused, and the
    // connection goes on.
    owner
        .connection
        .send_line(&json!({"id":2,"method":"session.list","params":{}}).to_string())
        .unwrap();
    assert_eq!(
        owner.get(&session).unwrap().status,
        harness_records::SessionStatus::Open
    );
}

#[test]
fn a_closed_session_takes_no_file() {
    let world = World::new(
        vec![],
        json!({"attachments":{"media_types":["image/png"],"max_bytes":32}}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving
        .client
        .raw("close", "session.close", json!({ "session": session }));
    let refused = serving.client.put(&session, "image/png", PNG).unwrap_err();
    assert_eq!(refused.class.as_str(), "closed");
    assert!(serving.end().success());
}
