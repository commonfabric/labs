//! Checks the unmodified survey sources through the native compiler.
#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_compiler::*;

use std::time::Duration;

fn request(name: &str, entry: &str) -> CompileRequest {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../base/pattern-language/survey")
        .join(name);
    let modules = std::fs::read_dir(root)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| matches!(p.extension().and_then(|x| x.to_str()), Some("ts" | "tsx")))
        .map(|p| {
            (
                p.file_name().unwrap().to_str().unwrap().to_string(),
                std::fs::read_to_string(p).unwrap(),
            )
        })
        .collect();
    CompileRequest {
        entry: entry.into(),
        modules,
        lock: None,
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

// A type failure must be identical at both stages. A lowering failure requires
// a successful type check of every module, including the other Topics entry.
type Fixture = (&'static str, Option<(usize, usize)>);
fn survey(name: &str, entry: &str, expected: CompileResponse, fixture: Option<Fixture>) {
    let mut req = request(name, entry);
    resolve_bindings(&req).unwrap();
    let local = check_types(&req);
    let child = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"))
        .check_types(&req, TIMEOUT, MEMORY)
        .unwrap();
    assert_eq!(local.encode().unwrap(), child.encode().unwrap());
    let typed =
        matches!(&expected,CompileResponse::Rejected(ds) if ds[0].rule.starts_with("PLAN-"));
    if typed {
        let CompileResponse::Analyzed {
            analysis,
            executable: None,
            ..
        } = local
        else {
            panic!("{local:?}")
        };
        for module in req.modules.keys() {
            assert!(!analysis[module].types.is_empty(), "{module}");
        }
    } else {
        assert_eq!(local, expected);
    }
    compile(&req, &expected);
    if let Some((lock, diff)) = fixture {
        req.lock = Some(PlanLock::parse(lock).unwrap());
        req.lock_mode = LockMode::Check;
        assert_eq!(typed, diff.is_some());
        let locked = if let Some((added, retired)) = diff {
            diagnostic(
                entry,
                1,
                1,
                "PLAN-11",
                &format!("lock differs by {added} additions and {retired} retirements"),
            )
        } else {
            expected
        };
        compile(&req, &locked);
    }
}

#[test]
fn lunch_poll() {
    survey(
        "lunch-poll",
        "main.tsx",
        diagnostic(
            "main.tsx",
            92,
            35,
            "PLAN-61",
            "cannot lower nested field read .principal",
        ),
        Some((
            include_str!("fixtures/lunch-poll.plan.lock"),
            Some((48, 86)),
        )),
    );
}

const TOPICS: &str = include_str!("fixtures/topics.plan.lock");

#[test]
fn topics() {
    survey(
        "topics",
        "main.ts",
        diagnostic(
            "main.ts",
            104,
            3,
            "PLAN-61",
            "switch statements require branch lowering",
        ),
        Some((TOPICS, Some((30, 89)))),
    );
}

#[test]
fn topics_ui() {
    survey(
        "topics",
        "ui.tsx",
        diagnostic(
            "ui.tsx",
            124,
            5,
            "PLAN-61",
            "mutable bindings require local variable lowering",
        ),
        Some((TOPICS, Some((49, 113)))),
    );
}

#[test]
fn home() {
    survey(
        "home",
        "main.tsx",
        diagnostic(
            "main.tsx",
            261,
            77,
            "Unresolved type",
            "give each record a distinct literal tag",
        ),
        Some((include_str!("fixtures/home.plan.lock"), None)),
    );
}

#[test]
fn fabrichat() {
    survey(
        "fabrichat",
        "main.tsx",
        diagnostic(
            "main.tsx",
            65,
            5,
            "Unresolved type",
            "intersection requires records or rows",
        ),
        Some((include_str!("fixtures/fabrichat.plan.lock"), None)),
    );
}

const OBJECT: &str = "object is outside LANG-100, write a record type or JSX.Element";

#[test]
fn mixed_list() {
    survey(
        "mixed-list",
        "main.tsx",
        diagnostic("main.tsx", 196, 36, "Unresolved type", OBJECT),
        None,
    );
}
#[test]
fn mixed_board() {
    survey(
        "mixed-board",
        "main.tsx",
        diagnostic("main.tsx", 399, 32, "Unresolved type", OBJECT),
        None,
    );
}
