//! FOLLOW-3. Updates the server's own patterns from other versions of them, as
//! the first start after a release does.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "support/release_cli.rs"]
mod release_cli;

use std::{
    collections::BTreeMap,
    env, fs,
    path::Path,
    process::{Command, Stdio},
};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LinkedPlan, LockMode, PlanLock,
    compile_in_process,
};
use commonfabric_core_identity::{SigningKey, releases::SignedStatement};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, decode_executable},
};
use commonfabric_core_server::directory::system::{
    HOME_ROOT, PROPOSALS, Pattern, publish_at, published,
};
use commonfabric_core_store::{binding::Store, schema::RelationKey};
use commonfabric_core_verify::{PlanRejection, PlanSchema, REFUSED, UNDECLARED};
use release_cli::{Server, database, did, setup};
use serde_json::{Value, json};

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

/// A release rewrites the stored rows of a list whose rows have a new field.
/// Nearly every list in Home names the current principal as its reader.
#[test]
fn a_home_in_use_takes_an_update_that_rewrites_its_private_rows() {
    let mut modules = HOME_ROOT.request.modules.clone();
    for (file, from, to) in [
        ("model.ts", "  queue: Default<string, \"\">;\n}", "}"),
        (
            "model.ts",
            "status: label, space, queue }",
            "status: label, space }",
        ),
        ("model.ts", "    run.queue = queue;\n", ""),
        (
            "main.tsx",
            "agentRuns: state.runs.map((r) => ({\n      queue: r.queue,",
            "agentRuns: state.runs.map((r) => ({\n      queue: \"\",",
        ),
    ] {
        let source = modules.get_mut(file).unwrap();
        assert_eq!(source.matches(from).count(), 1, "{from}");
        *source = source.replace(from, to);
    }
    let earlier = version(&HOME_ROOT, modules);
    let (result, rows) = follow(&earlier, &HOME_ROOT);
    assert_eq!(result, "updated");
    let runs = earlier.compiled.updated_lock.relations.active["entry#Home.runs"];
    assert!(rows.contains_key(&runs), "{rows:?}");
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
            let earlier = earlier_version(&compiler, &source, pattern);
            match update(&earlier, pattern) {
                // A deployment also has instances of the pattern, with rows.
                saved if saved == "updated" => {
                    let (result, rows) = follow(&earlier, pattern);
                    println!("{dir}: {} relations had rows", rows.len());
                    result
                }
                result => result,
            }
        } else {
            "unchecked: The base commit has no such directory".into()
        };
        complete &= !result.starts_with("refused");
        println!("\n{dir} {} {result}", pattern.name());
    }
    assert!(complete);
}

/// Runs one command, and returns its reply or what it printed.
fn tried(s: &Server, n: u8, args: &[&str]) -> Result<Value, String> {
    let output = s
        .command(n, args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().replace('\n', " | ");
    if output.status.success() {
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
    } else {
        Err(format!("{} {}", text(&output.stdout), text(&output.stderr)))
    }
}

/// A trial: a space that the server of an older commit made and used is opened
/// by this server, and takes this server's release.
#[test]
#[ignore = "a trial"]
fn a_space_of_an_older_server_opens_and_takes_the_release() {
    let setting = |name| env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let commit = setting("CF_OLD_COMMIT");
    let old_server = setting("CF_OLD_SERVER");
    let old_cli = setting("CF_OLD_CLI");
    let (old_server, old_cli) = (Path::new(&old_server), Path::new(&old_cli));
    for (name, pattern) in patterns().into_iter().skip(1).take(1) {
        let say = |what: &str| println!("OLDER {commit} {name} {what}");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cli = setup(root);
        let lineage = hex::encode(pattern.plan.header.lineage.0);
        let steps = || -> Result<(), String> {
            let s = Server::start_program(old_server, root, old_cli);
            let catalog = format!("cf://{}/{}", &s.origin[5..], did(9));
            let space = tried(&s, 1, &["create", "--home"])?["address"]
                .as_str()
                .unwrap()
                .to_owned();
            let publisher = did(9);
            let follow = [
                "follow",
                &space,
                &lineage,
                "--source",
                &catalog,
                "--publisher",
                &publisher,
                "--mode",
                "auto",
                "--hold-ms",
                "0",
                "--keep-source",
            ];
            tried(&s, 1, &follow)?;
            tried(&s, 1, &["wake-followers", &catalog, &lineage])?;
            let owner = pattern.compiled.updated_lock.principal_input("owner");
            let bindings = owner.map_or(json!({}), |_| json!({"owner": did(1)}));
            let bindings = bindings.to_string();
            let instantiate = ["instantiate", &space, &lineage, "--bindings", &bindings];
            let app = tried(&s, 1, &instantiate)?["instance"]
                .as_str()
                .unwrap()
                .to_owned();
            let before = tried(&s, 1, &["describe", &app])?;
            say(&format!("made with the plan {}", before["plan_hash"]));
            for export in before["exports"].as_array().unwrap() {
                let Some(arguments) = arguments(&export["event"]) else {
                    continue;
                };
                let verb = format!("{app}/{}", export["name"].as_str().unwrap());
                let called = tried(&s, 1, &["call", &verb, &arguments.to_string()]);
                say(&format!("old call {} {}", export["name"], called.is_ok()));
            }
            let read = |s: &Server, app: &str| {
                let value = tried(s, 1, &["read", &format!("{app}/{name}")]);
                let text = value.map_or_else(|e| format!("error {e}"), |v| v.to_string());
                text.chars().take(1500).collect::<String>()
            };
            if name == "proposals" {
                say(&format!("old read {}", read(&s, &app)));
            }
            drop(s);
            // The journal of the older command line can have another format.
            let _ = fs::remove_file(root.join("journal-1"));
            let _ = fs::remove_dir_all(root.join("journal-1"));

            let s = Server::start(root, &cli);
            let [space, catalog, app] = [&space, &catalog, &app].map(|at| s.address(at));
            let opened = tried(&s, 1, &["describe", &app])?;
            say(&format!("opened with the plan {}", opened["plan_hash"]));
            if name == "proposals" {
                say(&format!("read at the start {}", read(&s, &app)));
            }
            let woken = tried(&s, 1, &["wake-followers", &catalog, &lineage]);
            say(&format!("woken {woken:?}"));
            let after = tried(&s, 1, &["describe", &app])?;
            let heads = tried(&s, 9, &["publications", &catalog])?;
            let mut heads = heads["edits"].as_array().unwrap().iter();
            let head = heads.find(|edit| edit["fields"]["1"] == lineage);
            let released = head.map(|head| head["fields"]["5"].clone());
            let current = Some(&after["plan_hash"]) == released.as_ref();
            say(&format!(
                "runs {}, the release is {released:?}, current: {current}",
                after["plan_hash"]
            ));
            say(&format!("follows {:?}", tried(&s, 1, &["follows", &space])));
            if name == "proposals" {
                say(&format!("read after {}", read(&s, &app)));
                let verb = format!("{app}/propose");
                let renamed = tried(&s, 1, &["call", &verb, r#"{"displayName":"later"}"#]);
                say(&format!("rename {renamed:?}"));
                say(&format!("read last {}", read(&s, &app)));
            }
            Ok(())
        };
        if let Err(error) = steps() {
            say(&format!("stopped: {error}"));
        }
    }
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

/// Uses an instance of the earlier version in a space that then follows the
/// releases of this server. Returns what came of the update, and how many rows
/// each relation had before it.
fn follow(earlier: &Pattern, pattern: &Pattern) -> (String, BTreeMap<u32, usize>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let key = SigningKey::from_seed(&[9; 32]);
    let refused = publish_at(&root.join("spaces"), &key, &[earlier]).unwrap();
    assert_eq!(refused, BTreeMap::new());
    // The start publishes the versions of this server.
    let s = Server::start(root, &cli);
    let catalog = format!("cf://{}/{}", &s.origin[5..], did(9));
    let lineage = hex::encode(pattern.plan.header.lineage.0);
    let space = s.call(1, &["create"])["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let follow = |s: &Server, space: &str, catalog: &str, mode: &str| {
        let source = ["--source", catalog, "--publisher", &did(9)];
        let settings = ["--mode", mode, "--hold-ms", "0", "--keep-source"];
        s.call(
            1,
            &[&["follow", space, &lineage][..], &source, &settings].concat(),
        );
    };
    follow(&s, &space, &catalog, "review");
    s.call(1, &["apply", &space, &lineage, "1"]);
    let owner = earlier.compiled.updated_lock.principal_input("owner");
    let bindings = owner.map_or(json!({}), |_| json!({"owner": did(1)}));
    let bindings = bindings.to_string();
    let instantiate = ["instantiate", &space, &lineage, "--bindings", &bindings];
    let app = s.call(1, &instantiate)["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let installed = s.call(1, &["describe", &app]);
    assert_eq!(installed["plan_hash"], hex::encode(earlier.hash().0));
    for export in installed["exports"].as_array().unwrap() {
        let Some(arguments) = arguments(&export["event"]) else {
            continue;
        };
        let verb = format!("{app}/{}", export["name"].as_str().unwrap());
        // A verb can refuse arguments that name nothing.
        s.command(1, &["call", &verb, &arguments.to_string()])
            .stderr(Stdio::null())
            .output()
            .unwrap();
    }
    drop(s);

    let store = Store::open(database(root, &space)).unwrap();
    let mut rows = BTreeMap::new();
    for &relation in earlier.plan.relations.keys() {
        let key = RelationKey {
            lineage: earlier.plan.header.lineage,
            relation,
        };
        let stored = store.read(|s| s.scan_relation(key)).unwrap().len();
        if stored > 0 {
            rows.insert(relation.0, stored);
        }
    }
    store.park().unwrap();

    let s = Server::start(root, &cli);
    let [space, catalog, app] = [&space, &catalog, &app].map(|at| s.address(at));
    follow(&s, &space, &catalog, "auto");
    s.command(1, &["wake-followers", &catalog, &lineage])
        .stderr(Stdio::null())
        .output()
        .unwrap();
    // The lock of the earlier version gives the release other numbers than a
    // new deployment has.
    let heads = s.call(9, &["publications", &catalog]);
    let mut heads = heads["edits"].as_array().unwrap().iter();
    let head = heads.find(|edit| edit["fields"]["1"] == lineage).unwrap();
    if s.call(1, &["describe", &app])["plan_hash"] == head["fields"]["5"] {
        return ("updated".into(), rows);
    }
    drop(s);
    let store = Store::open(database(root, &space)).unwrap();
    let follow = store.list_follows().unwrap().pop().unwrap();
    let catalog = Store::open(database(root, &catalog)).unwrap();
    let releases = catalog.list_release_statements(pattern.plan.header.lineage.0);
    let last = releases.unwrap().pop().unwrap();
    let last = SignedStatement::decode_stored(&last.bytes).unwrap();
    let digest = last.digest().unwrap();
    let refusal = store.release_refusal(follow.follow_id, digest, 0).unwrap();
    let reason = refusal.map_or("The space did not update".into(), |r| r.reason);
    (format!("refused: [follow] {reason}"), rows)
}

/// Arguments for a verb whose event has only plain values.
fn arguments(event: &Value) -> Option<Value> {
    if event.is_null() || event == "unit" {
        return Some(json!({}));
    }
    let fields = event["record"].as_array()?.iter().map(|field| {
        let value = match field["type"].as_str()? {
            // The key that signs the session of the command line.
            "string" if field["name"] == "delegate" => json!(did(1)),
            "string" => json!("used"),
            "number" | "int" => json!(1),
            "bool" => json!(true),
            "principal" => json!(did(1)),
            _ => return None,
        };
        Some((field["name"].as_str()?.to_owned(), value))
    });
    fields
        .collect::<Option<serde_json::Map<_, _>>>()
        .map(Value::Object)
}
