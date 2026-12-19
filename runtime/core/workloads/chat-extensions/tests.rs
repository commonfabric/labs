//! Runs Module 16 against separately compiled and durably installed extensions.

#![cfg(not(target_arch = "wasm32"))]

mod scenarios;
use std::{collections::BTreeSet, fs, path::Path, process::Command};

use commonfabric_core_exec::space_instance::following::release_bytes;
use commonfabric_core_ir::plan::{PlanHash, decode_hashed_executable};
use commonfabric_core_server::{auth::hex, http::PlanAssets};
use commonfabric_core_store::binding::Store;
use commonfabric_core_verify::InstalledPlan;
use serde::Deserialize;
use serde_json::json;

const SURVEY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../base/pattern-language/survey/chat-extensions"
);

#[derive(Deserialize)]
struct Manifest {
    entry: String,
    root: Artifact,
    links: Vec<Artifact>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Artifact {
    root: String,
    plan: String,
    plan_hash: String,
}

struct Bundle {
    lock: commonfabric_core_server::exec_core::composition::Lock,
    name: String,
    linked_names: Vec<String>,
    entry: String,
    root: PlanHash,
    imports: Vec<PlanHash>,
}

/// Compiles one entry from disk with its own lock and verifies its dependency closure.
fn install(store: &mut Store, entry: &str) -> Bundle {
    let out = tempfile::tempdir().unwrap();
    let dir = out.path();
    let command = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--locked",
            "--quiet",
            "-p",
            "commonfabric-core-compiler",
            "--",
            "--compile",
        ])
        .arg(Path::new(SURVEY).join(entry))
        .arg("--out-dir")
        .arg(dir)
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "{entry}: {}",
        String::from_utf8_lossy(&command.stderr)
    );
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.entry, entry);
    if entry == "chat.tsx" {
        assert_eq!(manifest.root.root, "entry#Chat");
        for link in &manifest.links {
            assert!(
                link.root.starts_with("entry#"),
                "Chat imports {}",
                link.root
            );
        }
    }
    let mut hashes = Vec::new();
    for artifact in manifest.links.iter().chain([&manifest.root]) {
        let bytes = fs::read(dir.join(&artifact.plan)).unwrap();
        let (plan, hash) = decode_hashed_executable(&bytes).unwrap();
        assert_eq!(hex(&hash.0), artifact.plan_hash);
        hashes.push(hash);
        println!(
            "{}",
            json!({
                "stage": "compile", "entry": entry, "declaration": artifact.root,
                "plan": artifact.plan_hash, "lineage": hex(&plan.header.lineage.0),
                "language": plan.header.language_version, "bytes": bytes.len()
            })
        );
    }
    let root = hashes.pop().unwrap();
    let assets = PlanAssets::catalog(dir, root, &[]).unwrap();
    store.take_work();
    assets
        .install(store)
        .unwrap_or_else(|e| panic!("{entry}: {e}"));
    let work = store.take_work();
    println!(
        "{}",
        json!({
            "stage": "install", "entry": entry, "writer_rows_read": work.rows_read,
            "writer_rows_written": work.rows_written, "writer_bytes_written": work.bytes_written
        })
    );
    Bundle {
        lock: serde_json::from_slice(&fs::read(dir.join("root.lock")).unwrap()).unwrap(),
        name: manifest.root.root,
        linked_names: manifest.links.into_iter().map(|a| a.root).collect(),
        entry: entry.to_owned(),
        root,
        imports: hashes,
    }
}

/// Checks the retained executable and its imports after the output directory is gone.
fn restore(store: &Store, bundle: &Bundle) -> InstalledPlan {
    let mut library = Vec::new();
    for &hash in &bundle.imports {
        let bytes = release_bytes(store, hash).unwrap().unwrap();
        let imports = library.iter().collect::<Vec<_>>();
        library.push(InstalledPlan::install_with_imports(&bytes, hash, &imports).unwrap());
    }
    let mut reader = store.reader().unwrap();
    let bytes = reader.read(|s| s.plan_bytes(bundle.root)).unwrap().unwrap();
    let imports = library.iter().collect::<Vec<_>>();
    let plan = InstalledPlan::install_with_imports(&bytes, bundle.root, &imports).unwrap();
    assert_eq!(plan.verified().hash(), bundle.root, "{}", bundle.entry);
    plan
}

fn independently_installed_roots_and_imports_survive_reopen() {
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(revision.status.success());
    let revision = String::from_utf8(revision.stdout).unwrap();
    println!("{}", json!({"stage": "setup", "revision": revision.trim()}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let chat = install(&mut store, "chat.tsx");
    let before = restore(&store, &chat).verified().hash();
    let mut entries = fs::read_dir(SURVEY)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".tsx") && name != "chat.tsx" && name != "sticker.tsx")
        .collect::<Vec<_>>();
    entries.sort();
    entries.push("sticker.tsx".into());
    assert_eq!(entries.len(), 19);
    let mut bundles = vec![chat];
    for entry in entries {
        let bundle = install(&mut store, &entry);
        assert!(!bundles[0].imports.contains(&bundle.root));
        bundles.push(bundle);
    }
    assert_eq!(
        bundles
            .iter()
            .map(|b| b.root)
            .collect::<BTreeSet<_>>()
            .len(),
        20
    );
    drop(store);
    let reopened = Store::open(&path).unwrap();
    for bundle in &bundles[1..] {
        restore(&reopened, bundle);
    }
    let after = restore(&reopened, &bundles[0]).verified().hash();
    assert_eq!(before, after);
    println!(
        "{}",
        json!({
            "stage": "reopen", "roots": bundles.len(),
            "chat_before": hex(&before.0), "chat_after": hex(&after.0)
        })
    );
}

/// Keep profile output together so each count and identity has one run.
#[test]
fn chat_extension_profiles() {
    for enabled in [false, true] {
        println!(
            "{}",
            json!({"stage":"profile","release_by_gesture":enabled,"skip_for_integrity":enabled,"gesture_release_exercised":false})
        );
        independently_installed_roots_and_imports_survive_reopen();
        scenarios::run(enabled);
        println!("{}", json!({"stage":"end_profile","enabled":enabled}));
    }
}
