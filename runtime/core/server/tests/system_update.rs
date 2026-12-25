//! FOLLOW-3. Updates the server's own patterns from other versions of them, as
//! the first start after a release does.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, env, fs, path::Path, time::Duration};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, SubprocessCompiler, compile_in_process,
};
use commonfabric_core_server::directory::system::{
    HOME_ROOT, PROFILE_ROOT, PROPOSALS, Pattern, update_from,
};

/// The server's own patterns with their directories in `patterns/system/`.
fn patterns() -> [(&'static str, &'static Pattern); 3] {
    [
        ("home", &HOME_ROOT),
        ("proposals", &PROPOSALS),
        ("profile", &PROFILE_ROOT),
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

/// Compiles another version of `pattern`.
fn version(
    pattern: &Pattern,
    modules: BTreeMap<String, String>,
    compile: impl Fn(&CompileRequest) -> CompileResponse,
) -> (CompileRequest, CompiledPlan) {
    let request = CompileRequest {
        modules,
        lock_mode: LockMode::InitWithLineage(pattern.plan.header.lineage.0),
        ..pattern.request.clone()
    };
    match compile(&request) {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => (request, *compiled),
        other => panic!("{other:?}"),
    }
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
    let earlier = vec![
        version(&HOME_ROOT, home, compile_in_process),
        version(&PROPOSALS, stricter, compile_in_process),
    ];
    let root = tempfile::tempdir().unwrap();
    let refused = update_from(root.path(), earlier).unwrap();
    assert_eq!(refused.len(), 1, "{refused:?}");
    let reason = &refused["Proposals"];
    let expected = "[upgrade] LoosenedConfidentiality(";
    assert!(reason.starts_with(expected), "{reason}");
}

/// The task sets both variables. It reads the lines that this prints.
#[test]
#[ignore = "started by deno task check-system-patterns"]
fn the_versions_of_the_base_commit_are_updated() {
    let setting = |name| env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let compiler = SubprocessCompiler::new(setting("CF_BASE_COMPILER"));
    let system = setting("CF_BASE_PATTERNS");
    let compile = |request: &CompileRequest| {
        let compiled = compiler.compile_isolated(request, Duration::from_secs(120), 1 << 30);
        compiled.unwrap_or_else(|e| panic!("The compiler of the base commit failed: {e}"))
    };
    let earlier = patterns().map(|(dir, pattern)| {
        let modules = modules(&Path::new(&system).join(dir));
        version(pattern, modules, compile)
    });
    let root = tempfile::tempdir().unwrap();
    let refused = update_from(root.path(), earlier.into()).unwrap();
    for (name, reason) in &refused {
        println!("\nrefused {name}: {reason}");
    }
    assert!(refused.is_empty(), "{refused:?}");
}
