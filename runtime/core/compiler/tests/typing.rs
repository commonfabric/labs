//! Stage 1b fixtures run in both compiler hosts.
#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_compiler::*;
use std::{collections::BTreeMap, time::Duration};
fn check(text: &str) -> CompileResponse {
    let req = CompileRequest {
        entry: "main.tsx".into(),
        modules: BTreeMap::from([("main.tsx".into(), text.into())]),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    };
    let local = compile_in_process(&req);
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    let remote = worker
        .compile_isolated(&req, Duration::from_secs(10), 256 << 20)
        .unwrap();
    assert_eq!(local.encode().unwrap(), remote.encode().unwrap());
    local
}
fn fixtures(group: &str) {
    let groups: BTreeMap<String, Vec<(String, String)>> =
        serde_json::from_str(include_str!("fixtures/typing.json")).unwrap();
    assert!(!groups[group].is_empty());
    for (rule, text) in &groups[group] {
        match check(text) {
            CompileResponse::Rejected(ds) => assert!(
                ds.iter().any(|d| &d.rule == rule),
                "{text}: expected {rule}, got {ds:?}"
            ),
            CompileResponse::Analyzed { .. } => assert_eq!(rule, "ok", "accepted {text}"),
        }
    }
}
#[test]
fn outside_language() {
    fixtures("outside_language");
}
#[test]
fn assignments() {
    fixtures("assignments");
}
#[test]
fn storage() {
    fixtures("storage");
}
#[test]
fn narrowing() {
    fixtures("narrowing");
}
#[test]
fn written_types_and_inference() {
    fixtures("written_types_and_inference");
}
#[test]
fn rows_references_handlers_and_templates() {
    fixtures("rows_references_handlers_and_templates");
}
#[test]
fn substitutions_and_guards() {
    fixtures("substitutions_and_guards");
}
#[test]
fn typing_consumes_the_remaining_work_budget() {
    let source = "interface R {a:number; b:string} const r:R={a:1,b:'ok'};";
    let mut req = CompileRequest {
        entry: "main.ts".into(),
        modules: BTreeMap::from([("main.ts".into(), source.into())]),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    };
    req.limits.work_budget = (source.len()..source.len() + 256)
        .find(|&work_budget| {
            let mut r = req.clone();
            r.limits.work_budget = work_budget;
            resolve_bindings(&r).is_ok()
        })
        .unwrap();
    let CompileResponse::Rejected(d) = compile_in_process(&req) else {
        panic!("typing ran without budget")
    };
    assert_eq!(d[0].rule, "D16");
    req.limits = Limits::default();
    assert!(matches!(
        compile_in_process(&req),
        CompileResponse::Analyzed { .. }
    ));
}
