//! FOLLOW-3. Updates the server's own patterns from other versions of them, as
//! the first start after a release does.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, env, fs, path::Path, process::Command};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LinkedPlan, LockMode, PlanLock,
    compile_in_process,
};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, decode_executable},
};
use commonfabric_core_server::directory::system::{
    HOME_ROOT, PROPOSALS, Pattern, publish_at, published,
};
use commonfabric_core_verify::{PlanRejection, PlanSchema, REFUSED, UNDECLARED};

/// The patterns that a start publishes, with their directories in
/// `patterns/system/`.
fn patterns() -> [(&'static str, &'static Pattern); 3] {
    let [home, proposals, profile] = published();
    [
        ("home", home),
        ("proposals", proposals),
        ("profile", profile),
    ]
}

/// The modules in the directory of a pattern, without its tests and what only
/// these read.
fn modules(dir: &Path) -> BTreeMap<String, String> {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".ts") || name.ends_with(".tsx"))
        .filter(|name| !name.contains(".test.") && !name.contains(".fixture."))
        .map(|name| {
            let source = fs::read_to_string(dir.join(&name)).unwrap();
            (name, source)
        })
        .collect()
}

/// Compiles another version of `pattern` with the compiler of this server.
fn version(pattern: &Pattern, modules: BTreeMap<String, String>) -> Pattern {
    let request = CompileRequest {
        modules,
        lock_mode: LockMode::InitWithLineage(pattern.plan.header.lineage.0),
        ..pattern.request.clone()
    };
    match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => Pattern::version(request, *compiled).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// Compiles the version of `pattern` in `dir` with another compiler. That one
/// writes files, which this server can read as it reads what a deployment has
/// stored. The messages between a server and its own compiler can change.
fn earlier_version(compiler: &str, dir: &Path, pattern: &Pattern) -> Pattern {
    let out = tempfile::tempdir().unwrap();
    let file = |name: &str| out.path().join(name);
    let lineage = pattern.compiled.updated_lock.lineage.clone();
    let empty = PlanLock::new(lineage).unwrap().to_json().unwrap();
    fs::write(file("earlier.lock"), empty).unwrap();
    let mut compile = Command::new(compiler);
    compile.arg("--compile").arg(dir.join("main.tsx"));
    compile.arg("--lock").arg(file("earlier.lock"));
    let made = compile.arg("--out-dir").arg(out.path()).output().unwrap();
    let errors = String::from_utf8_lossy(&made.stderr);
    assert!(made.status.success(), "{}: {errors}", dir.display());

    let manifest = fs::read(file("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    let artifact = |of: &serde_json::Value| {
        let text = |key: &str| of[key].as_str().unwrap().to_string();
        LinkedPlan {
            root: text("root"),
            plan_bytes: fs::read(file(&text("plan"))).unwrap(),
            plan_hash: hex::decode(text("planHash")).unwrap().try_into().unwrap(),
            debug_frame: fs::read(file(&text("debug"))).unwrap(),
            diagnostics: vec![],
            flows: vec![],
        }
    };
    let root = artifact(&manifest["root"]);
    let links = manifest["links"].as_array().unwrap();
    let compiled = CompiledPlan {
        root: root.root,
        links: links.iter().map(artifact).collect(),
        plan_bytes: root.plan_bytes,
        plan_hash: root.plan_hash,
        debug_frame: root.debug_frame,
        updated_lock: PlanLock::parse(&fs::read_to_string(file("root.lock")).unwrap()).unwrap(),
        diagnostics: vec![],
        flows: vec![],
    };
    let request = CompileRequest {
        modules: modules(dir),
        ..pattern.request.clone()
    };
    let version = Pattern::version(request, compiled);
    version.unwrap_or_else(|e| panic!("Cannot read the plan of {}: {e}", dir.display()))
}

/// The version of the base commit is read from the directory of the pattern, so
/// this has to give the modules that the server compiles.
#[test]
fn the_directory_of_a_pattern_has_the_modules_of_the_server() {
    let system = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system");
    for (dir, pattern) in patterns() {
        assert_eq!(modules(&system.join(dir)), pattern.request.modules, "{dir}");
    }
}

/// An installed pattern gets the updates of its lineage. With another one, the
/// installed instances would get none, and no update would be refused.
#[test]
fn the_lineages_of_the_patterns_stay() {
    let lineages = patterns().map(|(dir, pattern)| (dir, pattern.plan.header.lineage.0));
    let home = "b1f06a474ed64b956247e810e0c85637f6eb01e874eac315f823ff19aed58166";
    let expected = [
        ("home", hex::decode(home).unwrap().try_into().unwrap()),
        ("proposals", content_hash(br#"["Proposals"]"#)),
        ("profile", content_hash(br#"["Profile"]"#)),
    ];
    assert_eq!(lineages, expected);
}

#[test]
fn an_update_names_only_the_pattern_that_was_refused() {
    let mut stricter = PROPOSALS.request.modules.clone();
    let source = stricter.get_mut("main.tsx").unwrap();
    for (from, to) in [
        (
            "import {",
            "import {\n  type Confidential,\n  type CurrentPrincipal,",
        ),
        (
            "summary: string;",
            "summary: Confidential<string, readonly [{\n    \
                 type: \"https://commonfabric.org/cfc/atom/User\";\n    \
                 subject: CurrentPrincipal;\n  }]>;",
        ),
    ] {
        assert!(source.contains(from), "{from}");
        *source = source.replacen(from, to, 1);
    }
    let mut home = HOME_ROOT.request.modules.clone();
    let source = home.values_mut().find(|source| source.contains("14px"));
    let source = source.unwrap();
    *source = source.replace("14px", "13px");
    let earlier = [version(&HOME_ROOT, home), version(&PROPOSALS, stricter)];
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::generate().unwrap();
    let first = publish_at(root.path(), &key, &earlier.each_ref()).unwrap();
    assert_eq!(first, BTreeMap::new());
    let refused = publish_at(root.path(), &key, &published()).unwrap();
    assert_eq!(refused.len(), 1, "{refused:?}");
    let reason = &refused["Proposals"];
    let expected = "[upgrade] LoosenedConfidentiality(";
    assert!(reason.starts_with(expected), "{reason}");
}

/// A deployment can have a plan that this server would not install. The server
/// updates it only where it still reads the declarations of that plan.
#[test]
fn an_update_from_a_plan_that_the_server_refuses_is_not_passed_over() {
    let mut modules = PROPOSALS.request.modules.clone();
    let source = modules.get_mut("main.tsx").unwrap();
    *source = source.replace("Agent proposals", "Offers");
    let earlier = version(&PROPOSALS, modules);
    assert_eq!(update(&earlier, &PROPOSALS), "updated");
    REFUSED.lock().unwrap().insert(earlier.hash());
    let result = update(&earlier, &PROPOSALS);
    assert!(result.starts_with("unchecked: "), "{result}");
    UNDECLARED.lock().unwrap().insert(earlier.hash());
    let result = update(&earlier, &PROPOSALS);
    assert!(result.starts_with("refused: [unavailable] "), "{result}");
}

/// The task sets both variables. It reads the line that this prints for each
/// pattern.
#[test]
#[ignore = "started by deno task check-system-patterns"]
fn the_versions_of_the_base_commit_are_updated() {
    let setting = |name| env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let compiler = setting("CF_BASE_COMPILER");
    let system = setting("CF_BASE_PATTERNS");
    let mut complete = true;
    for (dir, pattern) in patterns() {
        let source = Path::new(&system).join(dir);
        let result = if source.exists() {
            update(&earlier_version(&compiler, &source, pattern), pattern)
        } else {
            "unchecked: The base commit has no such directory".into()
        };
        complete &= !result.starts_with("refused");
        println!("\n{dir} {} {result}", pattern.name());
    }
    assert!(complete);
}

/// Checks the earlier plan as an update checks the installed one. This has
/// fewer rules than an install, so a server can update a plan that it would not
/// install any more.
fn installed(earlier: &Pattern) -> Result<(), PlanRejection> {
    let links = earlier.compiled.links.iter().map(|link| {
        let plan = decode_executable(&link.plan_bytes).unwrap();
        (PlanHash(link.plan_hash), plan)
    });
    let links: Vec<_> = links.collect();
    PlanSchema::stored_bundle(&earlier.plan, earlier.hash(), &links).map(drop)
}

/// Updates a deployment that has the earlier version, and says what came of it.
fn update(earlier: &Pattern, pattern: &Pattern) -> String {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::generate().unwrap();
    if let Err(error) = publish_at(root.path(), &key, &[earlier]) {
        return match installed(earlier) {
            Ok(()) => format!("unchecked: Cannot install the earlier version: {error}"),
            Err(reason) => {
                format!("refused: [unavailable] Cannot read the installed plan: {reason:?}")
            }
        };
    }
    let refused = publish_at(root.path(), &key, &[pattern]).unwrap();
    match refused.get(pattern.name()) {
        Some(reason) => format!("refused: {reason}"),
        None if earlier.hash() == pattern.hash() => "unchanged".into(),
        None => "updated".into(),
    }
}
