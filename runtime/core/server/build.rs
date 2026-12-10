//! Compiles the authored workload before the server embeds and verifies it.

use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let repository = manifest.join("../../..");
    for input in [
        "base/pattern-compiler/src",
        "base/pattern-compiler/deno.jsonc",
        "base/pattern-language/src/authoring.ts",
        "base/pattern-language/src/prototype.ts",
        "base/pattern-language/deno.jsonc",
        "row-patterns/deno.jsonc",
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
    for (workload, title) in [
        ("fabrichat", "FabriChat"),
        ("home", "Home"),
        ("lunch_poll", "Lunch Poll"),
        ("topics", "Topics"),
    ] {
        let source = format!("row-patterns/playable/{workload}.ts");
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
        fs::write(out_dir.join(format!("{workload}.ts")), source_bytes)
            .expect("Embed compiler input");
        let artifact: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("Parse the checked workload artifact");
        for (key, filename) in [
            ("plan", format!("{workload}.json")),
            ("collections", format!("{workload}.collections.json")),
            ("fieldLock", format!("{workload}.fields.json")),
            ("display", format!("{workload}.display.json")),
        ] {
            let output = artifact
                .get(key)
                .filter(|part| part.is_object())
                .unwrap_or_else(|| panic!("{workload} artifact lacks {key}"));
            fs::write(out_dir.join(filename), output.to_string())
                .expect("Write the compiler output to OUT_DIR");
        }
    }
}
