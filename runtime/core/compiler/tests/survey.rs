//! Checks the unmodified survey sources through the native compiler.
#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_compiler::*;

use std::time::Duration;

fn request(name: &str, entry: &str) -> CompileRequest {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../base/pattern-language/survey")
        .join(name);
    let modules = commonfabric_core_compiler::collect_modules(entry, |name| {
        let path = root.join(name);
        if path.is_file() {
            std::fs::read_to_string(path).map(Some)
        } else {
            Ok(None)
        }
    })
    .unwrap();
    CompileRequest {
        entry: entry.into(),
        modules,
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }
}

const TIMEOUT: Duration = Duration::from_secs(10);
const MEMORY: usize = 256 << 20;

fn diagnostic(
    entry: &str,
    line: usize,
    column: usize,
    rule: &str,
    message: &str,
) -> CompileResponse {
    CompileResponse::Rejected(vec![Diagnostic {
        file: entry.into(),
        line,
        column,
        rule: rule.into(),
        severity: Severity::Error,
        message: message.into(),
    }])
}

fn compile(req: &CompileRequest, expected: &CompileResponse) {
    let local = compile_in_process(req);
    let child = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"))
        .compile_isolated(req, TIMEOUT, MEMORY)
        .unwrap();
    assert_eq!(local.encode().unwrap(), child.encode().unwrap());
    assert_eq!(&local, expected);
}

fn survey(name: &str, entry: &str, expected: CompileResponse) {
    let req = request(name, entry);
    resolve_bindings(&req).unwrap();
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    assert_eq!(check_types(&req), expected);
    assert_eq!(worker.check_types(&req, TIMEOUT, MEMORY).unwrap(), expected);
    compile(&req, &expected);
}

fn verified(req: &CompileRequest) -> Box<CompiledPlan> {
    let local = compile_in_process(req);
    let CompileResponse::Analyzed {
        executable: Some(ref plan),
        ..
    } = local
    else {
        panic!("{local:?}")
    };
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    let child = worker.compile_isolated(req, TIMEOUT, MEMORY).unwrap();
    assert_eq!(local.encode().unwrap(), child.encode().unwrap());
    let CompileResponse::Analyzed {
        executable: Some(other),
        ..
    } = child
    else {
        panic!()
    };
    assert_eq!(plan.plan_bytes, other.plan_bytes);
    assert_eq!(plan.plan_hash, other.plan_hash);
    assert_eq!(plan.updated_lock, other.updated_lock);
    assert_eq!(plan.flows, other.flows);
    assert!(!plan.flows.is_empty());
    let (decoded, hash) =
        commonfabric_core_ir::plan::decode_hashed_executable(&plan.plan_bytes).unwrap();
    let full = commonfabric_core_ir::plan::decode_plan(&plan.with_debug()).unwrap();
    assert_eq!(full.executable, decoded);
    let writes = decoded
        .labels
        .keys()
        .filter(|l| matches!(l, commonfabric_core_ir::plan::LabelTarget::SinkValue { .. }))
        .count();
    assert_eq!(plan.flows.len(), writes + decoded.views.len());
    // A guarded collection read can have a private query with no mounted view.
    let mut queries = decoded
        .views
        .values()
        .map(|view| view.query)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(queries.len(), decoded.views.len());
    for function in &decoded.functions {
        queries.extend(function.effects.reads.queries.iter().copied());
    }
    assert_eq!(queries, decoded.queries.keys().copied().collect());
    for handler in decoded.handlers.values() {
        // A handler can delegate its only write to a helper.
        let mut pending = vec![handler.function];
        let mut covered = false;
        while let Some(id) = pending.pop() {
            if plan.flows.iter().any(|f| f.function == id.0) {
                covered = true;
                break;
            }
            pending.extend(decoded.functions[id.0 as usize].calls.iter().copied());
        }
        assert!(covered, "missing D18 write for {:?}", handler.function);
    }
    assert_eq!(full.debug.unwrap().influences.len(), plan.flows.len());
    assert_eq!(hash.0, plan.plan_hash);
    let mut library = Vec::new();
    for link in &plan.links {
        let imports = library.iter().collect::<Vec<_>>();
        library.push(
            commonfabric_core_verify::InstalledPlan::install_with_imports(
                &link.plan_bytes,
                commonfabric_core_ir::plan::PlanHash(link.plan_hash),
                &imports,
            )
            .unwrap(),
        );
    }
    let imports = library.iter().collect::<Vec<_>>();
    assert_eq!(
        commonfabric_core_verify::verify_plan_with_imports(&decoded, &imports)
            .unwrap()
            .hash(),
        hash
    );
    other
}

fn executable(name: &str, entry: &str) {
    let mut req = request(name, entry);
    resolve_bindings(&req).unwrap();
    let typed = check_types(&req);
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    assert_eq!(typed, worker.check_types(&req, TIMEOUT, MEMORY).unwrap());
    let CompileResponse::Analyzed {
        analysis,
        executable: None,
        ..
    } = typed
    else {
        panic!("{typed:?}")
    };
    for module in req.modules.keys() {
        assert!(!analysis[module].types.is_empty());
    }
    let plan = verified(&req);
    req.lock = Some(plan.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    assert_eq!(verified(&req), plan);
}
#[test]
fn lunch_poll() {
    executable("lunch-poll", "main.tsx")
}
#[test]
fn topics() {
    executable("topics", "main.ts")
}
#[test]
fn topics_ui() {
    executable("topics", "ui.tsx")
}

#[test]
fn home() {
    executable("home", "main.tsx")
}

#[test]
fn fabrichat() {
    executable("fabrichat", "main.tsx")
}

const OBJECT: &str = "object is outside LANG-100, write a record type or JSX.Element";

#[test]
fn mixed_list() {
    survey(
        "mixed-list",
        "main.tsx",
        diagnostic("main.tsx", 196, 36, "Unresolved type", OBJECT),
    );
}
#[test]
fn mixed_board() {
    survey(
        "mixed-board",
        "main.tsx",
        diagnostic(
            "main.tsx",
            260,
            23,
            "Type error",
            "the event sends no detail",
        ),
    );
}

#[test]
fn differing_fixture_declarations_require_explicit_migration() {
    for (name, entry, lock) in [
        ("home", "main.tsx", include_str!("fixtures/home.plan.lock")),
        (
            "fabrichat",
            "main.tsx",
            include_str!("fixtures/fabrichat.plan.lock"),
        ),
        (
            "lunch-poll",
            "main.tsx",
            include_str!("fixtures/lunch-poll.plan.lock"),
        ),
        (
            "topics",
            "main.ts",
            include_str!("fixtures/topics.plan.lock"),
        ),
    ] {
        let mut req = request(name, entry);
        let before = PlanLock::parse(lock).unwrap();
        req.lock = Some(before);
        req.lock_mode = LockMode::Check;
        let result = compile_in_process(&req);
        let CompileResponse::Rejected(ref errors) = result else {
            panic!("unexpected lock match")
        };
        assert_eq!(errors[0].rule, "PLAN-11");
        compile(&req, &result);
    }
}

#[test]
fn topics_bounds_lists_before_delivery_and_probes_references_by_identity() {
    use commonfabric_core_ir::plan::*;
    let compiled = verified(&request("topics", "ui.tsx"));
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let (mut roots, mut lists, mut searches, mut details) = (0, 0, 0, 0);
    for q in plan.queries.values() {
        use Operator::*;
        let stages = q.nodes.iter().map(|n| &n.operator).collect::<Vec<_>>();
        match stages.as_slice() {
            [ApplyWithArguments { sources, .. }] if sources.is_empty() => roots += 1,
            [
                Scan { .. },
                Map { .. },
                Sort { compare, .. },
                Window { spec, .. },
                Project { filter: true, .. },
                Project { filter: false, .. },
            ] => {
                assert!(
                    commonfabric_core_verify::numeric_window_sort(&plan, *compare, spec).is_some()
                );
                lists += 1;
            }
            [
                Scan { .. },
                RecomputedSearch { function, .. },
                Window { .. },
                Project { filter: true, .. },
                Project { filter: false, .. },
            ] => {
                assert_eq!(plan.functions[function.0 as usize].calls.len(), 1);
                searches += 1;
            }
            [
                Scan { .. },
                Project {
                    filter: true,
                    sources,
                    arguments,
                    ..
                },
                Window { .. },
                Project { filter: false, .. },
            ] if sources.is_empty() && arguments.len() == 1 => details += 1,
            _ => panic!("Unbounded projection {stages:?}"),
        }
    }
    assert_eq!((roots, lists, searches, details), (1, 1, 1, 4));
    let lookups = plan
        .functions
        .iter()
        .flat_map(|f| &f.body.instructions)
        .filter(|i| {
            matches!(i.operation, Operation::RowResolve { .. })
                && matches!(
                    plan.types[i.result.unwrap().0 as usize],
                    TypeDef::Optional { .. }
                )
        })
        .count();
    assert_eq!(lookups, 4);
}
