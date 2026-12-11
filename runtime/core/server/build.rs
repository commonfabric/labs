//! Packages the default demo catalog as an external compiler artifact.

use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let repository = manifest.join("../../..");
    for input in [
        "base/pattern-compiler/src",
        "base/pattern-compiler/deno.jsonc",
        "base/pattern-language/src/authoring.ts",
        "base/pattern-language/src/prototype.ts",
        "base/pattern-language/src/search.ts",
        "base/pattern-language/src/search-log.ts",
        "base/pattern-language/src/tokenizer.ts",
        "base/pattern-language/src/unicode-data.json",
        "base/pattern-language/deno.jsonc",
        "row-patterns/deno.jsonc",
        "row-patterns/playable",
        "base/component-host/src",
        "base/component-host/deno.jsonc",
        "runtime/row-client/src/bindings/cf-input-entry.ts",
        "runtime/row-client/src/bindings/cf-checkbox-entry.ts",
        "runtime/row-client/src/address-entry.ts",
        "runtime/navigation/src/view.ts",
        "runtime/navigation/deno.jsonc",
        "base/addresses/src",
        "base/addresses/deno.jsonc",
        "base/identity/src/did.ts",
        "runtime/ui/src/v2/core",
        "runtime/ui/src/v2/styles",
        "runtime/ui/src/v2/components/cf-input",
        "runtime/ui/src/v2/components/cf-button",
        "runtime/ui/src/v2/components/cf-checkbox",
        "runtime/ui/src/v2/components/form/form-context.ts",
        "runtime/ui/src/v2/components/theme-context.ts",
        "runtime/ui/deno.jsonc",
        "deno.jsonc",
        "deno.lock",
        "mise.toml",
    ] {
        println!(
            "cargo:rerun-if-changed={}",
            repository.join(input).display()
        );
    }
    println!("cargo:rerun-if-env-changed=PATH");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    browser_bundle(
        &repository,
        &out_dir,
        "row-cf-button",
        "runtime/ui/src/v2/components/cf-button/index.ts",
    );
    browser_bundle(
        &repository,
        &out_dir,
        "row-cf-input",
        "runtime/row-client/src/bindings/cf-input-entry.ts",
    );
    browser_bundle(
        &repository,
        &out_dir,
        "row-address",
        "runtime/row-client/src/address-entry.ts",
    );
    browser_bundle(
        &repository,
        &out_dir,
        "row-cf-checkbox",
        "runtime/row-client/src/bindings/cf-checkbox-entry.ts",
    );
    let catalog_path = repository.join("row-patterns/playable/catalog.json");
    println!("cargo:rerun-if-changed={}", catalog_path.display());
    let mut catalog: Vec<serde_json::Value> =
        serde_json::from_slice(&fs::read(catalog_path).expect("Read demo catalog"))
            .expect("Parse demo catalog");
    let shell_style = repository.join("runtime/row-client/style.css");
    println!("cargo:rerun-if-changed={}", shell_style.display());
    let mut stylesheet = fs::read_to_string(shell_style).expect("Read the shell stylesheet");
    for entry in &mut catalog {
        let workload = entry["id"]
            .as_str()
            .expect("Read demo pattern ID")
            .to_owned();
        if let Some(path) = entry["stylesheet"].as_str() {
            assert!(
                !workload.is_empty()
                    && workload.bytes().all(|byte| byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_')),
                "Invalid catalog style scope"
            );
            assert_eq!(path, format!("row-patterns/playable/{workload}.css"));
            let path = repository.join(path);
            println!("cargo:rerun-if-changed={}", path.display());
            let rules = fs::read_to_string(path).expect("Read reviewed catalog CSS");
            stylesheet.push_str(&format!(
                "\n@scope (body[data-presentation-style=\"{workload}\"]) {{\n{rules}}}\n"
            ));
            entry["presentationStyle"] = workload.clone().into();
        }
        let title = entry["title"].as_str().expect("Read demo title");
        let source = entry["source"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("row-patterns/playable/{workload}.ts"));
        let lock = format!("row-patterns/playable/{workload}.lock.json");
        println!(
            "cargo:rerun-if-changed={}",
            repository.join(&lock).display()
        );
        println!(
            "cargo:rerun-if-changed={}",
            repository.join(&source).display()
        );
        let source_bytes = fs::read(repository.join(&source)).expect("Read the authored workload");
        let output = Command::new("deno")
            .current_dir(&repository)
            .args([
                "run",
                "--frozen",
                "--no-prompt",
                "--allow-read",
                "--allow-env",
                "base/pattern-compiler/src/cli.ts",
                "--artifact",
                &source,
                &lock,
                title,
            ])
            .output()
            .expect("Run the pinned repository Deno to compile workload sources");
        assert!(
            output.status.success(),
            "{workload} source compilation failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read(repository.join(&source)).expect("Reread compiler input"),
            source_bytes,
            "Workload changed during compilation"
        );

        let mut artifact: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("Parse the checked workload artifact");
        assert_eq!(
            artifact["source"]
                .as_str()
                .expect("Read compiler input")
                .as_bytes(),
            source_bytes
        );
        if let Some(modules) = artifact["display"]["sourceModules"].as_object() {
            let directory = repository.join(&source);
            let directory = directory.parent().expect("Read workload source directory");
            for (name, module) in modules {
                let name = Path::new(name);
                assert!(name.components().count() == 1 && name.file_name().is_some());
                let path = directory.join(name);
                println!("cargo:rerun-if-changed={}", path.display());
                assert_eq!(
                    fs::read(&path).expect("Reread compiled source module"),
                    module.as_str().expect("Read bundled module").as_bytes(),
                    "Source module changed during compilation: {}",
                    path.display()
                );
            }
        }
        for (key, filename) in [
            ("plan", format!("{workload}.json")),
            ("collections", format!("{workload}.collections.json")),
        ] {
            let output = artifact
                .get(key)
                .filter(|part| part.is_object())
                .unwrap_or_else(|| panic!("{workload} artifact lacks {key}"));
            fs::write(out_dir.join(filename), output.to_string())
                .expect("Write the compiler output to OUT_DIR");
        }
        let present_search = artifact["display"].get("publicSearchLookup").cloned();
        if let Some(predecessors) = entry
            .get_mut("predecessors")
            .and_then(serde_json::Value::as_array_mut)
        {
            for predecessor in predecessors {
                let path =
                    repository.join(predecessor["path"].as_str().expect("Read predecessor path"));
                println!("cargo:rerun-if-changed={}", path.display());
                let mut artifact: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).expect("Read retained predecessor"))
                        .expect("Parse retained predecessor");
                let plan = artifact.get("plan").expect("Read retained plan");
                let digest = format!("{:x}", Sha256::digest(plan.to_string().as_bytes()));
                assert_eq!(
                    predecessor["digest"].as_str(),
                    Some(digest.as_str()),
                    "Predecessor digest does not match its retained plan at {}",
                    path.display()
                );
                for declaration in [
                    "civilCalendar",
                    "collectionInputs",
                    "attachmentView",
                    "roomAdmission",
                    "roomDirectory",
                ] {
                    if let Some(value) = predecessor.get(declaration) {
                        artifact[declaration] = value.clone();
                    }
                }
                if predecessor["inheritPublicSearch"] == true {
                    let declared = present_search
                        .as_ref()
                        .expect("Retained public search requires a current source declaration");
                    artifact["display"]["publicSearchLookup"] = declared.clone();
                }
                predecessor["artifact"] = artifact;
            }
        }
        entry["file"] = source.into();
        for declaration in [
            "civilCalendar",
            "collectionInputs",
            "attachmentView",
            "roomAdmission",
            "roomDirectory",
        ] {
            if let Some(value) = entry.get(declaration) {
                artifact[declaration] = value.clone();
            }
        }
        entry["artifact"] = artifact;
    }
    fs::write(out_dir.join("style.css"), stylesheet).expect("Write the release stylesheet");
    fs::write(
        out_dir.join("demo-catalog.json"),
        serde_json::to_vec(&catalog).expect("Encode demo catalog"),
    )
    .expect("Write demo catalog");
}

fn browser_bundle(
    repository: &std::path::Path,
    out_dir: &std::path::Path,
    name: &str,
    entry: &str,
) {
    let output = Command::new("deno")
        .current_dir(repository)
        .args([
            "bundle",
            "--platform=browser",
            "--minify",
            "--sourcemap=external",
            "--frozen-lockfile",
            "--output",
        ])
        .arg(out_dir.join(format!("{name}.js")))
        .arg(entry)
        .output()
        .expect("Bundle the optional browser entry");
    assert!(
        output.status.success(),
        "Browser bundle {name} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(
        &fs::read(out_dir.join(format!("{name}.js.map"))).expect("Read bundle map"),
    )
    .expect("Parse bundle map");
    let sources = map["sources"].as_array().expect("Read bundle source list");
    if matches!(name, "row-cf-input" | "row-cf-button" | "row-cf-checkbox") {
        assert!(
            sources.iter().any(|source| source
                .as_str()
                .is_some_and(|path| { path.contains("/base/component-host/src/") })),
            "Missing shared component host in {name} bundle"
        );
    }
    for source in sources {
        let path = source.as_str().expect("Read bundle source path");
        assert!(
            !["/runtime-client/", "/runner/", "/html/"]
                .iter()
                .any(|prefix| path.contains(prefix)),
            "Full runtime dependency in {name} bundle: {path}"
        );
    }
}
