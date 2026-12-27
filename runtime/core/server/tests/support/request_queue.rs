//! A space with a stock request queue and a pattern that sends agent
//! requests to it, for tests that run a listener of their own.

use std::path::Path;

use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_exec::space_instance::{Session, SpaceInstance};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::directory::system::{Pattern, REQUESTS, REQUESTS_SOURCE};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    events::PrincipalId,
    labels::{Grant, LabelStore},
};

use super::installed;

pub const SINK: [u8; 32] = [8; 32];
pub const GRANT: [u8; 32] = [9; 32];
pub const SITE: SiteId = SiteId([10; 32]);

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

pub fn principal() -> PrincipalId {
    PrincipalId(key(1).did().to_bytes())
}

pub fn install_grant(store: &mut Store, grant: bool) {
    LabelStore::open(store)
        .unwrap()
        .write(store, |tx| {
            tx.intern_class(Label::default())?;
            if grant {
                tx.record_grant(Grant {
                    id: GRANT,
                    resource: SINK,
                    kind: "send".into(),
                    grantee: Atom::User(key(1).did().to_string()),
                    deadline: None,
                })?;
            }
            Ok(())
        })
        .unwrap();
}

pub fn spec() -> SinkSpec {
    SinkSpec {
        sink_id: SINK,
        ceiling: vec![],
        integrity: vec![],
        response_confidentiality: vec![],
        repeatable: true,
        idempotent: true,
        max_retries: 0,
        max_response_bytes: 4096,
    }
}

pub fn install_queue(dir: &Path) -> [u8; 32] {
    let mut store = Store::open(installed::path(dir, 10)).unwrap();
    install_grant(&mut store, true);
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), REQUESTS_SOURCE.as_bytes().to_vec())].into(),
        lock: REQUESTS
            .compiled
            .updated_lock
            .to_json()
            .unwrap()
            .into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &REQUESTS.plan,
                entry: "main.tsx",
                export: "HarnessRequests",
                debug: Some(&REQUESTS.compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    let mut core = SpaceInstance::open(store, false).unwrap();
    let session = Session {
        principal: principal(),
        session_signing_key: principal().0,
        acts_for: false,
    };
    let target = core
        .instantiate(
            session,
            REQUESTS.plan.header.lineage,
            &Default::default(),
            false,
            9,
        )
        .unwrap();
    core.into_store().unwrap().park().unwrap();
    // Both issuers can write. The workers have access only by delegation.
    installed::writer(dir, 10, 4);
    *target.instance_id.as_bytes()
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
