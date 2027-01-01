//! A space with a stock request queue and a pattern that sends agent
//! requests to it, for tests that run a listener of their own.

use std::path::Path;

use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::directory::system::Pattern;
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    events::PrincipalId,
};

use super::installed;

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

pub fn principal() -> PrincipalId {
    PrincipalId(key(1).did().to_bytes())
}

pub fn home(dir: &Path) {
    home_of(dir, &commonfabric_core_server::directory::system::HOME_ROOT);
}

/// Installs `pattern`, a version of the server's Home, in the home of `key(1)`.
pub fn home_of(dir: &Path, pattern: &Pattern) {
    let plan = &pattern.plan;
    installed::create(dir, 1, &key(1), plan);
    let mut store = Store::open(installed::path(dir, 1)).unwrap();
    for link in &pattern.compiled.links {
        store
            .install_plan(&decode_executable(&link.plan_bytes).unwrap())
            .unwrap();
    }
    let modules = pattern
        .request
        .modules
        .iter()
        .map(|(name, text)| (name.clone(), text.as_bytes().to_vec()))
        .collect();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules,
        lock: pattern
            .compiled
            .updated_lock
            .to_json()
            .unwrap()
            .into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan,
                entry: "main.tsx",
                export: "Home",
                debug: Some(&pattern.compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
}

pub fn install_work(dir: &Path, source: &str) -> (ExecutablePlan, String) {
    install_pattern(dir, 10, "Work", source)
}

/// Installs an export of `source` in the space `n`. The first pattern of a
/// space gives the lineage of its root. Patterns that one space holds need
/// exports with different names, which give them different lineages.
pub fn install_pattern(dir: &Path, n: u8, export: &str, source: &str) -> (ExecutablePlan, String) {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let compilation = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compilation
    else {
        panic!("{compilation:?}")
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    installed::create(dir, n, &key(1), &plan);
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    let mut store = Store::open(installed::path(dir, n)).unwrap();
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: "main.tsx",
                export,
                debug: Some(&compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
    (plan, compiled.updated_lock.lineage)
}
