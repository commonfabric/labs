//! The deployment files of the stock listener tests, and what a model service
//! sends and receives.

use std::{fs, path::Path};

use commonfabric_core_server::launch::Options;
use serde_json::{Value, json};

pub(super) fn deployment(root: &Path, services: Value) -> Options {
    fs::write(root.join("seed"), [99; 32]).unwrap();
    let config = json!({
        "listen":"127.0.0.1:0", "data_dir":".", "static_dir":"public",
        "signing_seed_file":"seed", "services":services, "creation":{"creators":{(super::socket::key(1).did().as_str()):2}}
    });
    fs::write(root.join("server.json"), config.to_string()).unwrap();
    Options {
        base: root.to_owned(),
        // A test program is not the compiler that an isolated compile starts.
        compile_mode: Some(commonfabric_core_server::compile::CompileMode::InProcess),
        ..Default::default()
    }
}

pub(super) fn credential(root: &Path, name: &str, origin: &str, token: &str) {
    let file = json!({"origin":origin, "bearer":token});
    fs::write(root.join(name), file.to_string()).unwrap();
}

/// The body with which the model `small` is asked one question.
pub(super) fn question(prompt: &str) -> Vec<u8> {
    let messages = [json!({"role":"user", "content":prompt})];
    json!({"model":"small", "messages":messages, "max_completion_tokens":16_384})
        .to_string()
        .into_bytes()
}

/// The whole HTTP response with which a model answers.
pub(super) fn answer(text: &str) -> Vec<u8> {
    let choices = [json!({"message":{"role":"assistant", "content":text}})];
    let body = json!({"choices":choices}).to_string();
    let length = body.len();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    )
    .into_bytes()
}
