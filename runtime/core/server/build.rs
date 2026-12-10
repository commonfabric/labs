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
    for workload in ["fabrichat", "home", "lunch_poll", "topics"] {
        let source = format!("row-patterns/playable/{workload}.ts");
        println!(
            "cargo:rerun-if-changed={}",
            repository.join(&source).display()
        );
        let output = Command::new("deno")
            .current_dir(&repository)
            .args([
                "run",
                "--frozen",
                "--no-prompt",
                "--allow-read",
                "--allow-env",
                "base/pattern-compiler/src/cli.ts",
                &source,
            ])
            .output()
            .expect("Run the pinned repository Deno to compile workload sources");
        assert!(
            output.status.success(),
            "{workload} source compilation failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::write(out_dir.join(format!("{workload}.json")), output.stdout)
            .expect("Write the compiler output to OUT_DIR");
    }
}
