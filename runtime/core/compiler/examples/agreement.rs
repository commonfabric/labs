//! Transports the TypeScript test harness's in-memory fixtures to stage 1b.
use commonfabric_core_compiler::{CompileRequest, Limits, LockMode, compile_in_process};
use std::io::BufRead;
fn main() {
    for line in std::io::stdin().lock().lines() {
        let (entry, modules) = serde_json::from_str(&line.unwrap()).unwrap();
        let response = compile_in_process(&CompileRequest {
            entry,
            modules,
            limits: Limits::default(),
            lock: None,
            lock_mode: LockMode::Init,
        });
        println!("{}", serde_json::to_string(&response).unwrap());
    }
}
