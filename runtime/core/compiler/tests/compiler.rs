//! Runs native analysis and isolated compilation on the same requests.
//! Fixtures come from the TypeScript CLI with `--init-lock` on each main entry.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    emit::{EmitError, emit, new_plan},
    isolated::{Failure, read_frame},
    lock::{Declarations, Diff, Edits, LockError},
    *,
};
use commonfabric_core_ir::bundle as ir_bundle;
use commonfabric_core_ir::plan::{
    ExportFieldId, InputId, LineageId, TypeDef, decode_executable, executable_hash,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    process::{Command, Stdio},
    time::Duration,
};

fn request(source: &str) -> CompileRequest {
    CompileRequest {
        entry: "main.tsx".into(),
        modules: BTreeMap::from([("main.tsx".into(), source.into())]),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    }
}

fn child() -> SubprocessCompiler {
    SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"))
}

fn parity(req: &CompileRequest) -> CompileResponse {
    let local = compile_in_process(req);
    let isolated = child()
        .compile_isolated(req, Duration::from_secs(10), 256 << 20)
        .unwrap();
    assert_eq!(local.encode().unwrap(), isolated.encode().unwrap());
    local
}

fn success(req: &CompileRequest) -> Analysis {
    match parity(req) {
        CompileResponse::Analyzed { analysis, .. } => analysis,
        other => panic!("{other:?}"),
    }
}

fn rejected(req: &CompileRequest) -> Diagnostic {
    match parity(req) {
        CompileResponse::Rejected(mut errors) => errors.remove(0),
        other => panic!("{other:?}"),
    }
}

fn survey(name: &str, entry: &str, source: &str, json: &str) {
    let lock = PlanLock::parse(json).unwrap();
    assert_eq!(lock.to_json().unwrap(), json);
    let declarations = Declarations {
        relations: lock
            .relations
            .active
            .iter()
            .map(|(k, id)| (k.clone(), lock.fields[id].active.keys().cloned().collect()))
            .collect(),
        derived_sites: lock.derived_sites.active.keys().cloned().collect(),
        handlers: lock.handlers.active.keys().cloned().collect(),
        views: lock.views.active.keys().cloned().collect(),
        templates: lock.templates.active.keys().cloned().collect(),
        exports: lock.exports.active.keys().cloned().collect(),
        policies: lock.policies.active.keys().cloned().collect(),
        renames: vec![],
    };
    let (fresh, _) = LockMode::Init
        .reconcile(None, &lock.lineage, &declarations, &BTreeMap::new())
        .unwrap();
    assert_eq!(fresh, lock);
    let mut req = request(source);
    req.entry = entry.into();
    req.modules = BTreeMap::from([(entry.into(), source.into())]);
    req.lock = Some(lock);
    req.lock_mode = LockMode::Check;
    let analysis = resolve_bindings(&req).unwrap();
    let expected = req.lock.as_ref().unwrap();
    let lineage = lock::default_lineage(&analysis, &req.entry);
    assert_eq!(lineage, expected.lineage);
    assert_eq!(analysis.len(), req.modules.len());
    for (file, module) in analysis {
        eprintln!(
            "{name}/{file} {} symbols, {} references",
            module.symbols,
            module.references.len()
        );
        assert!(module.symbols > 10);
        assert_eq!(module.imports, [AUTHORING_MODULE]);
        assert!(
            module
                .references
                .iter()
                .any(|r| r.export == "pattern" && r.called)
        );
        assert!(
            module
                .references
                .iter()
                .any(|r| r.export == "handler" && r.called)
        );
    }
}

macro_rules! survey_case {
    ($test:ident,$name:literal,$entry:literal) => {
        #[test]
        fn $test() {
            survey(
                $name,
                $entry,
                include_str!(concat!(
                    "../../../../base/pattern-language/survey/",
                    $name,
                    "/",
                    $entry
                )),
                include_str!(concat!("fixtures/", $name, ".plan.lock")),
            );
        }
    };
}

survey_case!(lunch_poll, "lunch-poll", "main.tsx");
survey_case!(topics, "topics", "main.ts");
survey_case!(fabrichat, "fabrichat", "main.tsx");
survey_case!(home, "home", "main.tsx");

#[test]
fn aliases_follow_symbols_across_reexports_and_shadowing() {
    let mut req = request(
        "import {p as q} from './lib'; const y=q; const x=y; x<{},{}>(()=>({})); function f(x:number){return x}",
    );
    req.modules.insert(
        "lib/index.ts".into(),
        "export {default as p} from '../b.ts'".into(),
    );
    req.modules.insert(
        "b.ts".into(),
        "import * as a from './a'; const make=a.start; export default make;".into(),
    );
    req.modules.insert(
        "a.ts".into(),
        "export {pattern as start} from '@commonfabric/pattern-language'".into(),
    );
    let analysis = success(&req);
    let calls: Vec<_> = analysis[&req.entry]
        .references
        .iter()
        .filter(|r| r.called)
        .map(|r| r.export.as_str())
        .collect();
    assert_eq!(calls, ["pattern"]);
    // Binding alone must also handle forward aliases and a shadowing call.
    req.modules.insert(
        req.entry.clone(),
        "import {p as q} from './lib'; const x=y; const y=q; x(); function f(x){x()}".into(),
    );
    let bindings = resolve_bindings(&req).unwrap();
    let called: Vec<_> = bindings[&req.entry]
        .references
        .iter()
        .filter(|r| r.called)
        .map(|r| r.export.as_str())
        .collect();
    assert_eq!(called, ["pattern"]);
}

#[test]
fn child_failure_is_separate_from_a_source_diagnostic() {
    let req = request("export const x=0");
    assert!(matches!(
        child().compile_isolated(&req, Duration::ZERO, 256 << 20),
        Err(Failure::Timeout)
    ));
    assert!(matches!(
        child().compile_isolated(&req, Duration::from_secs(10), 1),
        Err(Failure::MemoryLimit)
    ));
    assert!(matches!(
        SubprocessCompiler::new("/usr/bin/false").compile_isolated(
            &req,
            Duration::from_secs(10),
            256 << 20
        ),
        Err(Failure::Crashed(status)) if status.code() == Some(1)
    ));
    let missing = SubprocessCompiler::new("/missing/compiler")
        .compile_isolated(&req, Duration::from_secs(10), 256 << 20)
        .unwrap_err();
    assert!(
        missing
            .to_string()
            .starts_with("the child could not be run: "),
        "{missing}"
    );
    success(&req);
}

#[test]
fn a_worker_refuses_an_argument_it_does_not_know() {
    let output = Command::new(env!("CARGO_BIN_EXE_commonfabric-compiler"))
        .args(["268435456", "--cpu-second=10"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "commonfabric-compiler: Unknown worker argument --cpu-second=10\n"
    );
}

#[test]
fn direct_emission_is_canonical_and_verified() {
    let mut plan = new_plan(LineageId([1; 32]));
    plan.types.push(TypeDef::Unit);
    let result = emit(&plan).unwrap();
    assert_eq!(decode_executable(&result.bytes).unwrap(), plan);
    assert_eq!(result.hash, executable_hash(&plan).unwrap());
    plan.header.format_version = 999;
    assert!(matches!(emit(&plan), Err(EmitError::Invalid(_))));
}

#[test]
fn bundle_hash_covers_entry_sources_and_optional_lock() {
    let mut b = SourceBundle {
        entry: "a.ts".into(),
        modules: BTreeMap::from([("z.tsx".into(), "é".into()), ("a.ts".into(), "".into())]),
        lock: None,
    };
    let initial = b.hash().unwrap();
    let bytes = b.encode().unwrap();
    let shared = ir_bundle::SourceBundle::decode(&bytes).unwrap();
    assert!(bytes.starts_with(b"CFSB\x02"));
    assert_eq!(initial, shared.hash().unwrap().0);
    assert_eq!(shared.modules, b.modules);
    assert_eq!(shared.encode().unwrap(), bytes);
    assert_eq!(SourceBundle::decode(&bytes, initial).unwrap(), b);
    b.entry = "z.tsx".into();
    assert_ne!(initial, b.hash().unwrap());
    b.entry = "a.ts".into();
    b.modules.insert("a.ts".into(), "abc".into());
    let changed = b.hash().unwrap();
    assert_ne!(initial, changed);
    b.lock = Some(PlanLock::parse(include_str!("fixtures/home.plan.lock")).unwrap());
    assert_ne!(changed, b.hash().unwrap());
    let bytes = b.encode().unwrap();
    let shared = ir_bundle::SourceBundle::decode(&bytes).unwrap();
    assert_eq!(
        shared.lock.as_deref(),
        Some(include_bytes!("fixtures/home.plan.lock").as_slice())
    );
    assert_eq!(shared.hash().unwrap().0, b.hash().unwrap());
    assert_eq!(SourceBundle::decode(&bytes, b.hash().unwrap()).unwrap(), b);
    assert_eq!(
        SourceBundle::decode(&bytes, changed),
        Err(WireError::HashMismatch)
    );
}

#[test]
fn duplicate_unsorted_trailing_or_oversized_frames_are_refused() {
    let req = request("test");
    let bundle = SourceBundle {
        entry: req.entry.clone(),
        modules: [
            ("main.tsx".into(), "test".into()),
            ("more.tsx".into(), "".into()),
        ]
        .into(),
        lock: None,
    };
    let hash = bundle.hash().unwrap();
    let bytes = bundle.encode().unwrap();
    for path in [b"main.tsx", b"aaaa.tsx"] {
        let mut invalid = bytes.clone();
        let i = bytes.windows(8).position(|w| w == b"more.tsx").unwrap();
        invalid[i..i + 8].copy_from_slice(path);
        assert_eq!(
            SourceBundle::decode(&invalid, hash),
            Err(WireError::Invalid)
        );
    }
    let mut invalid = bytes;
    invalid.push(0);
    assert_eq!(
        SourceBundle::decode(&invalid, hash),
        Err(WireError::Invalid)
    );
    assert!(matches!(
        read_frame(&[255; 4][..]),
        Err(Failure::Protocol(WireError::TooLarge))
    ));
    assert!(read_frame(&[0, 0, 0, 2, 1][..]).is_err());
    let req = request("");
    assert_eq!(CompileRequest::decode(&req.encode().unwrap()).unwrap(), req);
}

#[test]
fn diagnostics_report_the_offending_module_and_utf16_location() {
    let mut req = request("import './bad';");
    req.modules
        .insert("bad.ts".into(), "// line one\nconst bad = ;".into());
    let error = rejected(&req);
    assert_eq!(
        (
            error.file.as_str(),
            error.rule.as_str(),
            error.line,
            error.column
        ),
        ("bad.ts", "parse", 2, 13)
    );
    req.modules
        .insert("bad.ts".into(), "const a=1; const a=2;".into());
    assert_eq!(rejected(&req).rule, "scope");
}

#[test]
fn closed_import_graph_rejects_missing_external_and_cyclic_edges() {
    for spec in [
        "../escape",
        "https://example.org/a.ts",
        "/a.ts",
        "./missing",
        "bare",
    ] {
        assert_eq!(
            rejected(&request(&format!("import '{spec}'"))).rule,
            "PLAN-3"
        );
    }
    let mut req = request("import { absent } from './part'");
    req.modules
        .insert("part.ts".into(), "export const other=0".into());
    assert_eq!(rejected(&req).rule, "PLAN-4");
    req.modules
        .insert("part.ts".into(), "export * from './main.tsx'".into());
    assert!(rejected(&req).message.contains("cyclic"));
    for source in [
        "import(someName)",
        "import('./missing')",
        "type T=import('./missing').T",
    ] {
        assert_eq!(rejected(&request(source)).rule, "PLAN-3");
    }
}

#[test]
fn paths_and_limits_precede_any_parse() {
    for path in [
        "../main.ts",
        "a/../b.ts",
        "./a.ts",
        "C:/a.ts",
        "/a.ts",
        "a//b.ts",
        "a\0.ts",
        "a\\b.ts",
        "a.js",
    ] {
        let mut req = request("const =");
        req.modules.insert(path.into(), "".into());
        assert_eq!(rejected(&req).rule, "PLAN-3");
    }
    let mut req = request("const =");
    req.limits.max_modules = 0;
    assert_eq!(rejected(&req).rule, "D16");
    req.limits = Limits {
        work_budget: 1,
        ..Default::default()
    };
    assert_eq!(rejected(&req).rule, "D16");
    req.limits = Limits {
        max_total_bytes: 6,
        ..Default::default()
    };
    assert_eq!(rejected(&req).rule, "D16");
    let mut large = request(&" ".repeat(128 * 1024));
    large.limits.max_total_bytes = 5;
    assert_eq!(rejected(&large).rule, "D16");
    let mut req = request("const =");
    req.modules.insert("z.ts".into(), "(".repeat(20000));
    assert_eq!(rejected(&req).rule, "D16");
}

#[test]
fn a_flat_module_at_the_marker_limit_is_distinct_from_a_deep_expression() {
    // Each empty block contributes one opening delimiter and resets depth.
    let flat = "{}\n".repeat(2048);
    success(&request(&flat));
    let error = rejected(&request(&format!("{flat}{{}}")));
    assert_eq!(error.rule, "D16");
    assert_eq!((error.line, error.column), (2049, 1));
    assert!(error.message.contains("2049 markers, maximum 2048"));
    assert!(error.message.contains("imported file"));

    // The assignment and each character of && count toward the chain.
    for (prefix, rest) in [
        (format!("const x = {}1 ", "1 + ".repeat(255)), "+ 1;"),
        (
            format!("const x = {}true &", "true && ".repeat(127)),
            "& true;",
        ),
    ] {
        let chain = rejected(&request(&format!("{prefix}{rest}")));
        assert_eq!(chain.rule, "D16");
        assert_eq!((chain.line, chain.column), (1, prefix.len() + 1));
        assert!(
            chain
                .message
                .contains("operator chain exceeds 256 operator markers")
        );
        assert!(chain.message.contains("Split the expression"));
    }
}

#[test]
fn nested_expressions_are_checked_before_parsing() {
    let mut req = request("const a='((((('; /* ((( */ const b= (1);");
    req.limits.max_nesting_depth = 1;
    success(&req);
    for source in ["((1))", "[[]]", "const s=`x${(1)}`", "type T=A<B<C>>"] {
        req.modules.insert(req.entry.clone(), source.into());
        let error = rejected(&req);
        assert_eq!(error.rule, "D16");
        assert_eq!(error.message, "nesting limit exceeded");
    }
    assert_eq!(rejected(&request(&"!".repeat(20000))).rule, "D16");
}

#[test]
fn lock_modes_preserve_lineage_and_require_explicit_creation() {
    let mut req = request("const a=true");
    for mode in [LockMode::Check, LockMode::Update] {
        req.lock_mode = mode;
        assert_eq!(rejected(&req).rule, "PLAN-11");
    }
    req.lock_mode = LockMode::Init;
    req.lock = Some(PlanLock::new("0".repeat(64)).unwrap());
    assert_eq!(rejected(&req).rule, "PLAN-11");
    req.lock_mode = LockMode::Check;
    success(&req);
    req.lock_mode = LockMode::Update;
    success(&req);
    req.lock.as_mut().unwrap().version = 2;
    assert_eq!(rejected(&req).rule, "PLAN-11");
}

#[test]
fn lock_parser_rejects_corrupt_namespaces() {
    let json = include_str!("fixtures/lunch-poll.plan.lock");
    for changed in [
        json.replace("1936927154", "3842450623"),
        json.replacen("\"active\"", "\"active\": {}, \"active\"", 1),
        json.replacen("\"name\":", "\"n\\u0061me\": 5, \"name\":", 1),
        json.replacen("\"487392666\"", "\"999\"", 1),
        json.replacen("\"version\": 1", "\"version\": 2", 1),
        json.replacen("\"version\": 1", "\"version\": 1, \"extra\": 1", 1),
    ] {
        assert!(PlanLock::parse(&changed).is_err());
    }
}

#[test]
fn a_repeated_declaration_is_refused_with_its_name() {
    let error = |policies: &[&str]| {
        let declarations = Declarations {
            policies: policies.iter().map(|name| name.to_string()).collect(),
            ..Default::default()
        };
        match LockMode::Init.reconcile(None, &"a".repeat(64), &declarations, &BTreeMap::new()) {
            Err(LockError::Invalid(reason)) => reason,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        error(&["Page.title:floor", "Page.title:floor"]),
        "duplicate declaration Page.title:floor in policies"
    );
    assert_eq!(error(&[""]), "empty declaration");
}

#[test]
fn strict_check_reports_changes_and_renames_keep_site_and_field_ids() {
    let lineage = "a".repeat(64);
    let mut decl = Declarations {
        relations: vec![("r".into(), vec!["field".into()])],
        derived_sites: vec!["site".into()],
        ..Default::default()
    };
    let (first, _) = LockMode::Init
        .reconcile(None, &lineage, &decl, &BTreeMap::new())
        .unwrap();
    let id = first.relations.active["r"];
    let field = first.fields[&id].active["field"];
    let reconcile =
        |mode: LockMode, d: &Declarations, edits| mode.reconcile(Some(&first), &lineage, d, &edits);
    assert_eq!(
        reconcile(LockMode::Check, &decl, BTreeMap::new())
            .unwrap()
            .0,
        first
    );
    decl.derived_sites[0] = "new".into();
    decl.relations[0].1[0] = "other".into();
    assert!(matches!(
        reconcile(LockMode::Check, &decl, BTreeMap::new()),
        Err(LockError::Changes(_))
    ));
    assert!(matches!(
        reconcile(LockMode::Update, &decl, BTreeMap::new()),
        Err(LockError::Ambiguous { .. })
    ));
    let rename = |from: &str, to: &str| Edits {
        renames: vec![(from.into(), to.into())],
        ..Default::default()
    };
    let edits = BTreeMap::from([
        (format!("fields/{id}"), rename("field", "other")),
        ("derivedSites".into(), rename("site", "new")),
    ]);
    let (second, diff) = reconcile(LockMode::Update, &decl, edits).unwrap();
    assert_eq!(diff.renamed.len(), 2);
    assert_eq!(second.fields[&id].active["other"], field);
    assert_eq!(first.site_id("site"), second.site_id("new"));
    let (retired, _) =
        reconcile(LockMode::Update, &Declarations::default(), BTreeMap::new()).unwrap();
    assert_eq!(retired.relations.retired, [id]);
    assert_eq!(retired.fields[&id].retired, [field]);
    assert_eq!(
        PlanLock::parse(&retired.to_json().unwrap()).unwrap(),
        retired
    );
    let (third, _) = LockMode::Update
        .reconcile(Some(&retired), &lineage, &decl, &BTreeMap::new())
        .unwrap();
    assert_ne!(third.relations.active["r"], id);
    assert_eq!(third.fields[&id].retired, [field]);
}

#[test]
fn star_and_namespace_reexports_track_the_original_symbol() {
    let mut req = request(
        "import * as all from './barrel'; const alias=all.api.handler; alias<void,{}>(()=>{}); all.pattern<{},{}>(()=>({}));",
    );
    req.modules.insert(
        "barrel.ts".into(),
        "export * from './a'; export * as api from './a';".into(),
    );
    req.modules.insert(
        "a.ts".into(),
        "export * from '@commonfabric/pattern-language'".into(),
    );
    let a = success(&req);
    let calls: Vec<_> = a[&req.entry]
        .references
        .iter()
        .filter(|r| r.called)
        .map(|r| r.export.as_str())
        .collect();
    assert_eq!(calls, ["handler", "pattern"]);
}

#[test]
fn deadline_covers_blocked_stdin_and_output_limit_stops_a_noisy_child() {
    // Both stand-ins take a single numeric argument, like the real child.
    // A request larger than the pipe buffer blocks a synchronous writer.
    let large = request(&" ".repeat(512 * 1024));
    assert!(matches!(
        SubprocessCompiler::new("/bin/sleep").compile_isolated(
            &large,
            Duration::from_millis(50),
            30
        ),
        Err(Failure::Timeout)
    ));
    assert!(matches!(
        SubprocessCompiler::new("/usr/bin/yes").compile_isolated(
            &large,
            Duration::from_secs(10),
            30
        ),
        Err(Failure::Protocol(WireError::TooLarge))
    ));
    success(&request("export {}"));
}

#[test]
fn jsx_and_prefix_depth_precede_oxc() {
    for text in [
        "<div><span><i/></span></div>",
        "!!!true",
        "new new new A",
        "void void void 1",
    ] {
        let mut req = request(text);
        req.limits.max_nesting_depth = 2;
        assert_eq!(rejected(&req).rule, "D16");
    }
}

#[test]
fn destructured_namespace_and_default_exports_keep_identity() {
    let mut req = request(
        "import * as lib from './lib'; const {language: {pattern: p}} = lib; const A = p<{},{}>(()=>({})); function f(p:number){return p}",
    );
    req.modules.insert(
        "lib.ts".into(),
        "export * as language from '@commonfabric/pattern-language'".into(),
    );
    assert_eq!(success(&req)[&req.entry].pattern_names, ["A"]);
}

#[test]
fn changes_to_limits_and_modes_leave_source_identity_alone() {
    let mut req = request("export {}");
    req.lock = Some(PlanLock::new("9".repeat(64)).unwrap());
    req.lock_mode = LockMode::Update;
    let hash = req.bundle_hash().unwrap();
    req.lock_mode = LockMode::Check;
    req.limits.work_budget -= 1;
    assert_eq!(req.bundle_hash().unwrap(), hash);
    assert_eq!(parity(&req), compile_in_process(&req));
}

#[test]
fn interface_labels_cannot_supply_an_export_id() {
    let lineage = "a".repeat(64);
    let label = r#"event:["verb:entry#List.add","title"]"#;
    let exports = |name: &str| Declarations {
        exports: vec![name.into()],
        ..Default::default()
    };
    let (lock, _) = LockMode::Init
        .reconcile(None, &lineage, &exports(label), &BTreeMap::new())
        .unwrap();
    let output = "output:entry#List.count";
    let edits = Edits {
        renames: vec![(label.into(), output.into())],
        ..Default::default()
    };
    assert!(matches!(
        LockMode::Update.reconcile(
            Some(&lock),
            &lineage,
            &exports(output),
            &BTreeMap::from([("exports".into(), edits)])
        ),
        Err(LockError::Invalid(_))
    ));
}

#[test]
fn explicit_retirement_probes_past_a_reservation_in_another_namespace() {
    let lineage = "f".repeat(64);
    let decl = Declarations {
        handlers: vec!["h".into()],
        ..Default::default()
    };
    let (mut lock, _) = LockMode::Init
        .reconcile(None, &lineage, &decl, &BTreeMap::new())
        .unwrap();
    let candidate = lock.handlers.active.remove("h").unwrap();
    lock.exports.retired.push(candidate);
    lock.handlers.active.insert("old".into(), 42);
    let edits = BTreeMap::from([(
        "handlers".into(),
        Edits {
            retire: vec!["old".into()],
            ..Default::default()
        },
    )]);
    let (lock, _) = LockMode::Update
        .reconcile(Some(&lock), &lineage, &decl, &edits)
        .unwrap();
    assert_eq!(lock.handlers.active["h"], candidate + 1);
    assert_eq!(lock.handlers.retired, [42]);
    assert_eq!(lock.exports.retired, [candidate]);
}

fn order_declarations() -> Declarations {
    Declarations {
        relations: vec![
            ("orders".into(), vec!["quantity".into(), "amount".into()]),
            ("customers".into(), vec!["amount".into()]),
        ],
        derived_sites: vec!["orders/summaries/group".into(), "orders/row/create".into()],
        handlers: vec!["save".into()],
        views: vec!["visible".into()],
        templates: vec!["list".into()],
        exports: vec!["show".into()],
        policies: vec!["private".into()],
        renames: vec![],
    }
}

fn reconciled(
    mode: LockMode,
    previous: Option<&PlanLock>,
    declarations: &Declarations,
    edits: &[(String, Edits)],
) -> Result<(PlanLock, Diff), LockError> {
    let lineage = "21".repeat(32);
    mode.reconcile(
        previous,
        &lineage,
        declarations,
        &edits.iter().cloned().collect(),
    )
}

fn initial(declarations: &Declarations) -> PlanLock {
    reconciled(LockMode::Init, None, declarations, &[])
        .unwrap()
        .0
}

#[test]
fn an_empty_lock_has_the_committed_bytes() {
    // The TypeScript test helper `emptyPlanLock` writes the same file.
    let lock = PlanLock::new("0123456789abcdef".repeat(4)).unwrap();
    let json = include_str!("../../../../base/pattern-language/test/plan/empty.plan.lock");
    assert_eq!(lock.to_json().unwrap(), json);
    assert_eq!(PlanLock::parse(json).unwrap(), lock);
}

#[test]
fn declaration_order_leaves_lock_bytes_and_ids_alone() {
    let mut decl = order_declarations();
    let lock = initial(&decl);
    decl.relations.reverse();
    decl.derived_sites.reverse();
    decl.relations[1].1.reverse();
    let (checked, diff) = reconciled(LockMode::Check, Some(&lock), &decl, &[]).unwrap();
    assert_eq!(diff, Diff::default());
    assert_eq!(checked.to_json().unwrap(), lock.to_json().unwrap());
    assert_eq!(initial(&decl).to_json().unwrap(), lock.to_json().unwrap());
    let amount = |relation: &str| lock.fields[&lock.relations.active[relation]].active["amount"];
    assert_ne!(amount("orders"), amount("customers"));
}

#[test]
fn a_fresh_id_depends_on_its_lineage_namespace_and_path_only() {
    let fresh = |lineage: &str, handlers: &[&str]| {
        let decl = Declarations {
            handlers: handlers.iter().map(|&name| name.into()).collect(),
            views: vec!["orders/save".into()],
            ..Default::default()
        };
        LockMode::Init
            .reconcile(None, lineage, &decl, &BTreeMap::new())
            .unwrap()
            .0
    };
    let lineage = "21".repeat(32);
    let first = fresh(&lineage, &["orders/save"]);
    let id = first.handlers.active["orders/save"];
    assert_ne!(id, 0);
    assert_ne!(id, first.views.active["orders/save"]);
    let other_path = fresh(&lineage, &["orders/submit"]);
    assert_ne!(id, other_path.handlers.active["orders/submit"]);
    let other_lineage = fresh(&"22".repeat(32), &["orders/save"]);
    assert_ne!(id, other_lineage.handlers.active["orders/save"]);
    let with_sibling = fresh(&lineage, &["a/remove", "orders/save"]);
    assert_eq!(id, with_sibling.handlers.active["orders/save"]);
}

#[test]
fn a_check_reports_each_rename_and_addition_with_its_id() {
    let decl = order_declarations();
    let lock = initial(&decl);
    let before = lock.clone();
    let id = lock.relations.active["orders"];
    let field = lock.fields[&id].active["amount"];
    let mut changed = order_declarations();
    changed.relations[0] = ("purchases".into(), vec!["total".into(), "quantity".into()]);
    let rename = |from: &str, to: &str| Edits {
        renames: vec![(from.into(), to.into())],
        ..Default::default()
    };
    let fields = format!("fields/{id}");
    let edits = [
        ("relations".into(), rename("orders", "purchases")),
        (fields.clone(), rename("amount", "total")),
    ];
    let expected = Diff {
        renamed: vec![
            ("relations".into(), "orders".into(), "purchases".into(), id),
            (fields, "amount".into(), "total".into(), field),
        ],
        ..Default::default()
    };
    assert_eq!(
        reconciled(LockMode::Check, Some(&lock), &changed, &edits),
        Err(LockError::Changes(expected))
    );
    assert_eq!(lock, before);
    let (renamed, _) = reconciled(LockMode::Update, Some(&lock), &changed, &edits).unwrap();
    assert_eq!(renamed.relations.active["purchases"], id);
    assert_eq!(renamed.fields[&id].active["total"], field);
    assert!(renamed.fields[&id].retired.is_empty());

    let mut missing = lock.clone();
    let handler = missing.handlers.active.remove("save").unwrap();
    assert_eq!(
        reconciled(LockMode::Check, Some(&missing), &decl, &[]),
        Err(LockError::Changes(Diff {
            added: vec![("handlers".into(), "save".into(), handler)],
            ..Default::default()
        }))
    );
}

/// A contract numbers an input by its name, and each pattern has a number of its own
/// for it.
#[test]
fn a_lock_finds_the_input_that_a_contract_names() {
    let inputs = ["entry#Card.team", "entry#Card.title", "entry#Page.team"];
    let lock = initial(&Declarations {
        exports: inputs.map(|input| format!("input:{input}")).to_vec(),
        ..Default::default()
    });
    let number = |name: &str| {
        let hash = Sha256::digest(name);
        ExportFieldId(u32::from_be_bytes(hash[..4].try_into().unwrap()))
    };
    for input in inputs {
        let (pattern, name) = input.split_once('.').unwrap();
        let own = InputId(lock.exports.active[&format!("input:{input}")]);
        assert_eq!(lock.contract_input(pattern, number(name)), Some(own));
    }
    assert_eq!(lock.contract_input("entry#Page", number("title")), None);
}

#[test]
fn a_replaced_field_needs_a_rename_or_a_retirement() {
    let items = |field: &str| Declarations {
        relations: vec![("items".into(), vec![field.into()])],
        ..Default::default()
    };
    let lock = initial(&items("price"));
    let relation = lock.relations.active["items"];
    let id = lock.fields[&relation].active["price"];
    let section = format!("fields/{relation}");
    assert_eq!(
        reconciled(LockMode::Update, Some(&lock), &items("cost"), &[]),
        Err(LockError::Ambiguous {
            section: section.clone(),
            missing: vec!["price".into()],
            added: vec!["cost".into()],
        })
    );
    let retire = Edits {
        retire: vec!["price".into()],
        ..Default::default()
    };
    let (replaced, diff) = reconciled(
        LockMode::Update,
        Some(&lock),
        &items("cost"),
        &[(section.clone(), retire)],
    )
    .unwrap();
    assert_ne!(replaced.fields[&relation].active["cost"], id);
    assert_eq!(replaced.fields[&relation].retired, [id]);
    assert_eq!(diff.retired, [(section, "price".into(), id)]);
}

/// Declares a contract for each item: the digit that makes its name, its verbs
/// and its fields with a policy.
fn contracts(items: &[(char, &[&str], &[&str])]) -> Declarations {
    let mut decl = order_declarations();
    for (digit, verbs, fields) in items {
        let path = contract(*digit);
        for verb in *verbs {
            decl.handlers.push(format!("{path}.{verb}"));
            decl.handlers.push(format!("provide:{path}.{verb}"));
        }
        let policies = fields.iter().map(|f| format!("{path}.{f}:Confidential"));
        decl.policies.extend(policies);
        decl.exports.push(path);
    }
    decl
}

fn contract(digit: char) -> String {
    format!("interface:{}", digit.to_string().repeat(64))
}

#[test]
fn a_changed_contract_keeps_its_ids_without_a_decision() {
    let lock = initial(&contracts(&[('a', &["send", "stop"], &["note"])]));
    let mut next = contracts(&[('b', &["send", "open"], &["note"])]);
    // Another change in the same section is not about the contract.
    next.exports.retain(|name| name != "show");
    let (saved, diff) = reconciled(LockMode::Update, Some(&lock), &next, &[]).unwrap();
    let (old, new) = (contract('a'), contract('b'));
    assert_eq!(saved.exports.active[&new], lock.exports.active[&old]);
    for name in ["{}.send", "provide:{}.send"] {
        let [old, new] = [&old, &new].map(|path| name.replace("{}", path));
        assert_eq!(saved.handlers.active[&new], lock.handlers.active[&old]);
    }
    let note = |path: &str| format!("{path}.note:Confidential");
    assert_eq!(
        saved.policies.active[&note(&new)],
        lock.policies.active[&note(&old)]
    );
    let retired = |name: &str| diff.retired.iter().any(|(_, old, _)| old == name);
    assert!(
        retired("show") && retired(&format!("{old}.stop")),
        "{diff:?}"
    );
    assert!(saved.handlers.active.contains_key(&format!("{new}.open")));
}

#[test]
fn contracts_that_changed_together_need_no_decision() {
    let member = |digit| format!("member:Page.peer.{}", contract(digit));
    let declared = |digits: [char; 2]| {
        let mut all = contracts(&digits.map(|digit| (digit, &["send"][..], &["note"][..])));
        all.exports.extend(digits.map(member));
        all
    };
    let lock = initial(&declared(['a', 'b']));
    let next = declared(['c', 'd']);
    let (saved, _) = reconciled(LockMode::Update, Some(&lock), &next, &[]).unwrap();
    let mut retired: Vec<_> = ['a', 'b']
        .into_iter()
        .flat_map(|digit| [contract(digit), member(digit)])
        .map(|name| lock.exports.active[&name])
        .collect();
    retired.sort();
    assert_eq!(saved.exports.retired, retired);
    assert_eq!(saved.exports.active["show"], lock.exports.active["show"]);
    assert_eq!(saved.handlers.retired.len(), 4);
    assert_eq!(saved.policies.retired.len(), 2);

    // An author can still say which one continues which. That leaves one
    // contract on each side.
    let edits = Edits {
        renames: vec![(contract('a'), contract('d'))],
        ..Default::default()
    };
    let edits = [("exports".into(), edits)];
    let (saved, _) = reconciled(LockMode::Update, Some(&lock), &next, &edits).unwrap();
    for (old, new) in [('a', 'd'), ('b', 'c')] {
        let [old, new] = [old, new].map(contract);
        assert_eq!(saved.exports.active[&new], lock.exports.active[&old]);
        let [old, new] = [old, new].map(|path| format!("{path}.send"));
        assert_eq!(saved.handlers.active[&new], lock.handlers.active[&old]);
    }

    let one = initial(&contracts(&[('a', &["send"], &[])]));
    let edits = Edits {
        retire: vec![contract('a')],
        ..Default::default()
    };
    let edits = [("exports".into(), edits)];
    let next = contracts(&[('b', &["send"], &[])]);
    let (saved, _) = reconciled(LockMode::Update, Some(&one), &next, &edits).unwrap();
    let id = one.exports.active[&contract('a')];
    assert_ne!(saved.exports.active[&contract('b')], id);
    assert_eq!(saved.exports.retired, [id]);
    assert_eq!(saved.handlers.retired.len(), 2);
}

/// The author gives a verb a number that the verb with its own name would take.
#[test]
fn a_decision_about_a_verb_goes_before_the_name_of_another_one() {
    let lock = initial(&contracts(&[('a', &["send", "post"], &[])]));
    let next = contracts(&[('b', &["post"], &[])]);
    let [send, old, new] = [('a', "send"), ('a', "post"), ('b', "post")]
        .map(|(digit, verb)| format!("{}.{verb}", contract(digit)));
    let edits = Edits {
        renames: vec![(send.clone(), new.clone())],
        ..Default::default()
    };
    let edits = [("handlers".into(), edits)];
    let (saved, _) = reconciled(LockMode::Update, Some(&lock), &next, &edits).unwrap();
    assert_eq!(saved.handlers.active[&new], lock.handlers.active[&send]);
    let retired = &saved.handlers.retired;
    assert!(retired.contains(&lock.handlers.active[&old]));
}

/// A contract cannot continue a name that an author wrote, so the question is
/// only about the author's names.
#[test]
fn a_changed_contract_does_not_answer_for_other_names() {
    let lock = initial(&contracts(&[('a', &[], &[])]));
    let mut next = contracts(&[('b', &[], &[])]);
    next.exports[0] = "display".into();
    assert_eq!(
        reconciled(LockMode::Update, Some(&lock), &next, &[]),
        Err(LockError::Ambiguous {
            section: "exports".into(),
            missing: vec!["show".into()],
            added: vec!["display".into()],
        })
    );
}

#[test]
fn an_author_can_change_the_type_of_an_instance_without_a_decision() {
    let page = |contract: &str| {
        let source = r#"
            import {pattern, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
            export const Page = pattern(({card}:PatternState<{card:InstanceRef<CONTRACT>}>)=>({title:card.title}));
        "#;
        request(&source.replace("CONTRACT", contract))
    };
    let lock = |req: &CompileRequest| match parity(req) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => plan.updated_lock,
        other => panic!("{other:?}"),
    };
    let numbers = |lock: &PlanLock| {
        let contracts = lock.exports.active.iter();
        let contracts = contracts.filter(|(name, _)| name.starts_with("interface:"));
        contracts.map(|(_, id)| *id).collect::<Vec<_>>()
    };
    let nested = "{title:string;author:InstanceRef<{name:string}>}";
    let [one, two] = [page("{title:string}"), page(nested)].map(|req| lock(&req));

    let mut next = page("{title:string;note:string}");
    next.lock = Some(one.clone());
    next.lock_mode = LockMode::Check;
    let error = rejected(&next);
    // The addition is the entry of the new field in the input (`member:`).
    assert_eq!(
        error.message,
        "lock differs by 1 additions, 0 retirements and 1 renames"
    );
    next.lock_mode = LockMode::Update;
    assert_eq!(numbers(&lock(&next)), numbers(&one));

    // The name of a type changes with each type inside it.
    let mut next = page(&nested.replace("name:string", "name:string;note:string"));
    next.lock = Some(two.clone());
    next.lock_mode = LockMode::Update;
    let saved = numbers(&lock(&next));
    assert_eq!(saved.len(), 2);
    assert!(numbers(&two).iter().all(|id| !saved.contains(id)));
}

#[test]
fn site_ids_require_an_active_and_unique_path() {
    let lock = initial(&order_declarations());
    let site = lock.site_id("orders/row/create").unwrap();
    assert_ne!(site, lock.site_id("orders/summaries/group").unwrap());
    assert!(matches!(
        lock.site_id("orders/row/insert"),
        Err(LockError::Invalid(_))
    ));
    let mut repeated = order_declarations();
    repeated.derived_sites = vec!["same/path".into(), "same/path".into()];
    assert!(matches!(
        reconciled(LockMode::Update, Some(&lock), &repeated, &[]),
        Err(LockError::Invalid(_))
    ));
}

#[test]
fn a_fresh_id_probes_past_active_and_retired_ids_and_wraps_to_one() {
    let handler = Declarations {
        handlers: vec!["save".into()],
        ..Default::default()
    };
    let candidate = initial(&handler).handlers.active["save"];
    let next = |id: u32| id.wrapping_add(1).max(1);
    let decl = Declarations {
        views: vec!["view".into()],
        ..handler
    };
    let mut occupied = PlanLock::new("21".repeat(32)).unwrap();
    occupied.policies.retired.push(candidate);
    occupied.views.active.insert("view".into(), next(candidate));
    let (lock, _) = reconciled(LockMode::Update, Some(&occupied), &decl, &[]).unwrap();
    assert_eq!(lock.handlers.active["save"], next(next(candidate)));

    // A lock that reserves one ID in two namespaces does not parse.
    for active in [true, false] {
        let mut value: serde_json::Value =
            serde_json::from_str(&occupied.to_json().unwrap()).unwrap();
        value["handlers"] = if active {
            serde_json::json!({"active": {"save": candidate}, "retired": []})
        } else {
            serde_json::json!({"active": {}, "retired": [candidate]})
        };
        assert!(matches!(
            PlanLock::parse(&value.to_string()),
            Err(LockError::Invalid(_))
        ));
    }

    // This name's first candidate is close to the maximum ID, so the lock can
    // reserve every ID from there on.
    let name = "h139940";
    let decl = Declarations {
        handlers: vec![name.into()],
        ..Default::default()
    };
    let start = initial(&decl).handlers.active[name];
    assert!(start > u32::MAX - 16_384);
    let mut full = PlanLock::new("21".repeat(32)).unwrap();
    full.exports.retired = (start..=u32::MAX).collect();
    let (lock, _) = reconciled(LockMode::Update, Some(&full), &decl, &[]).unwrap();
    assert_eq!(lock.handlers.active[name], 1);
}

#[test]
fn javascript_object_property_names_are_ordinary_lock_names() {
    let decl = Declarations {
        relations: vec![("__proto__".into(), vec!["constructor".into()])],
        ..Default::default()
    };
    let lock = initial(&decl);
    let id = lock.relations.active["__proto__"];
    let parsed = PlanLock::parse(&lock.to_json().unwrap()).unwrap();
    assert_eq!(parsed, lock);
    assert_ne!(parsed.fields[&id].active["constructor"], 0);
}

#[test]
fn lock_parser_rejects_duplicate_members_at_each_level() {
    let json = initial(&order_declarations()).to_json().unwrap();
    for (member, duplicate) in [
        ("\"save\":", "\"save\": 9, \"save\":"),
        ("\"save\":", "\"s\\u0061ve\": 9, \"save\":"),
        ("\"version\":", "\"version\": 1, \"version\":"),
        ("\"version\":", "\"v\\u0065rsion\": 1, \"version\":"),
        (
            "\"handlers\":",
            "\"handlers\": {\"active\": {}, \"retired\": []}, \"handlers\":",
        ),
    ] {
        assert!(json.contains(member));
        let changed = json.replacen(member, duplicate, 1);
        assert!(
            matches!(PlanLock::parse(&changed), Err(LockError::Invalid(_))),
            "{duplicate}"
        );
    }
}

#[test]
fn positions_use_utf16_columns_across_crlf_and_unicode_line_breaks() {
    let error = rejected(&request(
        "// heading\r\n// comment\u{2028}'😀'; import 'missing'",
    ));
    assert_eq!((error.line, error.column), (3, 14));
}

#[test]
fn valid_bundle_with_an_invalid_nonentry_file_has_no_partial_result() {
    let mut req = request("import './bad'; export const a = 0;");
    req.modules.insert("bad.ts".into(), "const = ;".into());
    assert_eq!(rejected(&req).file, "bad.ts");
}

#[test]
fn disconnected_module_graph_is_rejected_at_the_first_surplus_file() {
    let mut req = request("export {x} from './bridge';");
    req.modules
        .insert("bridge.ts".into(), "export * from './leaf';".into());
    req.modules
        .insert("leaf.ts".into(), "export const x = 1;".into());
    assert_eq!(success(&req).len(), 3);
    req.modules
        .insert("extra.ts".into(), "import './other';".into());
    req.modules
        .insert("other.ts".into(), "export const y = 2;".into());
    let d = rejected(&req);
    assert_eq!(d.rule, "PLAN-91");
    assert_eq!(d.file, "extra.ts");
    assert!(d.message.contains("unreachable"));
}

#[test]
fn reachability_includes_side_effect_imports_even_at_the_bundle_limit() {
    let mut req = request(&" ".repeat(MAX_MODULE_BYTES));
    let mut entry = String::new();
    let count = req.limits.max_total_bytes / MAX_MODULE_BYTES;
    for n in 1..count {
        entry.push_str(&format!("import './part{n}';\n"));
        req.modules
            .insert(format!("part{n}.ts"), " ".repeat(MAX_MODULE_BYTES));
    }
    assert_eq!(rejected(&req).rule, "PLAN-91");
    entry.push_str(&" ".repeat(MAX_MODULE_BYTES - entry.len()));
    req.modules.insert(req.entry.clone(), entry);
    assert_eq!(success(&req).len(), count);
}
