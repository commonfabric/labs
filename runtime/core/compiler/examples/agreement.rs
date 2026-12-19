//! Transports the TypeScript test harness's in-memory fixtures to stage 1b.

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use commonfabric_core_compiler::{CompileRequest, Limits, LockMode, check_types};
    use std::io::BufRead;

    for line in std::io::stdin().lock().lines() {
        let (entry, modules) = serde_json::from_str(&line.unwrap()).unwrap();
        let response = check_types(&CompileRequest {
            entry,
            modules,
            limits: Limits::default(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
        });
        println!("{}", serde_json::to_string(&response).unwrap());
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
