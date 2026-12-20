//! Checks the CLI frames against an independent compilation of the Home sources.

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, compile_in_process, flow::Decision, flow::Verdict,
};
use commonfabric_core_ir::plan::{PlanHash, ViewId, decode_executable};
use commonfabric_core_verify::{InstalledPlan, verify_plan, verify_plan_with_imports};
use std::{env, fs, path::PathBuf};

/// A deferred decision still requires the kernel at execution.
fn report(name: &str, flows: &[Verdict]) {
    let mut allowed = 0;
    let mut deferred = 0;
    for flow in flows {
        match flow.decision {
            Decision::Allowed => allowed += 1,
            Decision::DecidedAtRunTime => deferred += 1,
            Decision::Refused => panic!("Refused {flow:?}"),
        }
    }
    println!("{name} verified, {allowed} allowed, {deferred} deferred");
}

fn main() {
    let dir = PathBuf::from(
        env::args_os()
            .nth(1)
            .expect("Pass the CLI output directory"),
    );
    let open = env::args().nth(2).as_deref() == Some("open");
    let files: &[&str] = if open {
        &["open.tsx"]
    } else {
        &["main.tsx", "model.ts", "cards.tsx"]
    };
    let request = CompileRequest {
        entry: files[0].into(),
        modules: files
            .iter()
            .map(|&path| (path.to_owned(), fs::read_to_string(path).unwrap()))
            .collect(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let plan = match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => plan,
        other => panic!("Expected a Home plan, got {other:?}"),
    };
    assert_eq!(plan.links.len(), if open { 2 } else { 4 });
    let mut installed = Vec::new();
    for (i, link) in plan.links.iter().enumerate() {
        let bytes = fs::read(dir.join(format!("link-{i}.plan"))).unwrap();
        assert_eq!(bytes, link.plan_bytes);
        let child = decode_executable(&bytes).unwrap();
        assert_eq!(verify_plan(&child).unwrap().hash().0, link.plan_hash);
        installed.push(
            InstalledPlan::install_with_imports(&bytes, PlanHash(link.plan_hash), &[]).unwrap(),
        );
        report(&link.root, &link.flows);
    }
    let bytes = fs::read(dir.join("root.plan")).unwrap();
    assert_eq!(bytes, plan.plan_bytes);
    let root = decode_executable(&bytes).unwrap();
    assert_eq!(root.sub_plans.len(), installed.len());
    if open {
        let child = |name: &str| {
            let index = plan
                .links
                .iter()
                .position(|link| link.root == name)
                .unwrap();
            installed[index].verified()
        };
        let preview = child("entry#Preview");
        let note = child("entry#Note");
        let (&id, _) = preview
            .executable()
            .interface
            .requires
            .first_key_value()
            .unwrap();
        let view = preview
            .member_view(id, ViewId(id.0), &note)
            .unwrap()
            .unwrap();
        assert!(note.executable().views[&view].template.is_some());
        println!("InstanceRef<Piece> resolves to Note {view:?}");
    } else {
        for name in ["toggleTask", "createPiece"] {
            let id = plan.updated_lock.handlers.active[&format!("model.ts#{name}")];
            let handler = commonfabric_core_ir::plan::HandlerId(id);
            assert!(root.handlers[&handler].bound);
            assert!(root.interface.verbs.values().all(|v| v.handler != handler));
        }
    }
    let imports = installed.iter().collect::<Vec<_>>();
    let verified = verify_plan_with_imports(&root, &imports).unwrap();
    assert_eq!(verified.hash().0, plan.plan_hash);
    report(&plan.root, &plan.flows);
}
