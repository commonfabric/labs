//! `cf completion` needs no key or deployment, and the wrapper answers it
//! without building.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
};

use tempfile::TempDir;

const WRAPPER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../bin/cf");

fn script(shell: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_cf"))
        .args(["completion", shell])
        .env_clear()
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

fn executable(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Runs `completion zsh` from a wrapper in a checkout where `cargo` fails.
fn wrapper(checkout: &TempDir, wrapper: &Path) -> Output {
    let root = checkout.path();
    let manifest = root.join("runtime/core/cf/Cargo.toml");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::write(manifest, "").unwrap();
    executable(
        &root.join("bin/cargo"),
        "#!/bin/sh\necho built >&2\nexit 9\n",
    );
    Command::new("sh")
        .arg(wrapper)
        .args(["completion", "zsh"])
        .env("CF_LABS_ROOT", root)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .output()
        .unwrap()
}

#[test]
fn the_zsh_script_completes_values_and_paths() {
    let script = script("zsh");
    assert!(script.starts_with("#compdef cf\n"));
    assert!(script.contains(":MODE:(auto review)'"));
    assert!(script.contains(":KEY:_files'"));
    assert!(script.contains(":role:(sender reader writer owner)'"));
    // A space address needs a lookup, so no file names are offered for it.
    assert!(script.contains("':space:'"));
    assert!(!script.contains(":_default'"));
    assert!(!script.contains("compile-worker"));
}

#[test]
fn each_supported_shell_has_a_script() {
    for shell in ["bash", "fish", "zsh", "elvish", "powershell"] {
        assert!(script(shell).contains("recovery-phrase"), "{shell}");
    }
}

#[test]
fn the_wrapper_uses_a_stale_binary_without_building() {
    let checkout = TempDir::new().unwrap();
    let core = checkout.path().join("runtime/core");
    executable(
        &core.join("target/debug/cf"),
        "#!/bin/sh\necho \"ran $*\"\n",
    );
    let old = fs::File::open(core.join("target/debug/cf")).unwrap();
    old.set_modified(std::time::UNIX_EPOCH).unwrap();
    let output = wrapper(&checkout, Path::new(WRAPPER));
    assert_eq!(output.stdout, b"ran completion zsh\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn an_installed_wrapper_falls_back_to_the_default_checkout() {
    let default = TempDir::new().unwrap();
    let root = default.path();
    executable(
        &root.join("runtime/core/target/debug/cf"),
        "#!/bin/sh\necho default\n",
    );
    let installed = root.join("cf");
    let source = fs::read_to_string(WRAPPER).unwrap();
    let setting = format!("DEFAULT_LABS_ROOT=\"{}\"", root.display());
    fs::write(
        &installed,
        source.replace("DEFAULT_LABS_ROOT=\"\"", &setting),
    )
    .unwrap();
    let output = wrapper(&TempDir::new().unwrap(), &installed);
    assert_eq!(output.stdout, b"default\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn the_wrapper_says_when_there_is_no_binary() {
    let output = wrapper(&TempDir::new().unwrap(), Path::new(WRAPPER));
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.starts_with("cf: no completion script"), "{message}");
}
