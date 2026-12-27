//! Writes the deployment files used by the stock listener tests.

use std::{fs, path::Path};

use commonfabric_core_server::launch::Options;
use serde_json::{Value, json};

pub(super) fn deployment(root: &Path, sinks: Value) -> Options {
    fs::write(root.join("seed"), [99; 32]).unwrap();
    let config = json!({
        "listen":"127.0.0.1:0", "data_dir":".", "static_dir":"public",
        "signing_seed_file":"seed", "sinks":sinks, "creation":{"creators":{(super::socket::key(1).did().as_str()):2}}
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
