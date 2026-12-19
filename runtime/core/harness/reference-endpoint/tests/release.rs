//! A release consists of one executable. Exercise a copy with an empty
//! working directory and a separate process serving the endpoint.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::RwLock,
};

use harness_kit::temp::TempDir;
use harness_records::{BUNDLE_FILE, INDEX_FILE};

const SECRET: &str = "test-token-of-the-external-endpoint";

/// Keeps parallel `fs::copy` calls from overlapping `Command::spawn`, which
/// otherwise lets a forked child inherit a writable binary fd on Linux (`ETXTBSY`).
static COPY_LOCK: RwLock<()> = RwLock::new(());

fn command(dir: &Path) -> Command {
    let mut command = Command::new(dir.join("endpoint"));
    command.current_dir(dir).env("ENDPOINT_SECRET", SECRET);
    command
}

fn spawn(command: &mut Command) -> Child {
    let _guard = COPY_LOCK.read().unwrap();
    command.spawn().unwrap()
}

fn run_output(command: &mut Command) -> Output {
    let child = spawn(command.stdout(Stdio::piped()).stderr(Stdio::piped()));
    child.wait_with_output().unwrap()
}

fn status(command: &mut Command) -> ExitStatus {
    let mut child = spawn(command);
    child.wait().unwrap()
}

fn release() -> TempDir {
    let dir = TempDir::new("ep").unwrap();
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap();
    assert!(!dir.path().starts_with(checkout));
    let _guard = COPY_LOCK.write().unwrap();
    fs::copy(
        env!("CARGO_BIN_EXE_harness-reference-endpoint"),
        dir.path().join("endpoint"),
    )
    .unwrap();
    dir
}

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        if let Some(mut input) = self.0.stdin.take() {
            let _ = writeln!(input, "quit");
        }
        let _ = self.0.wait();
    }
}

fn outside(unix: bool) {
    let dir = release();
    let dir = dir.path();
    let address = if unix {
        dir.join("s").display().to_string()
    } else {
        "http://127.0.0.1:0".into()
    };
    let mut service = Service(spawn(
        command(dir)
            .args(["serve", &address])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    ));
    let mut output = BufReader::new(service.0.stdout.take().unwrap()).lines();
    let target = output.next().unwrap().unwrap();
    let address = if unix {
        harness_kit::http::Address::Unix(target.clone().into())
    } else {
        harness_kit::http::Address::Loopback(
            target.strip_prefix("http://").unwrap().parse().unwrap(),
        )
    };
    let auth = format!("Bearer {SECRET}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Content-Type", "application/json"),
    ];
    let body = include_bytes!("../../records/examples/CallRequest.list-flavors.json");
    let first = harness_kit::http::send(&address, "POST", "/calls", &headers, body).unwrap();
    assert_eq!(first.status, 200);
    let call: harness_records::CallRequest = serde_json::from_slice(body).unwrap();
    let path = format!("/calls/{}", call.context.call);
    let replay = harness_kit::http::send(&address, "GET", &path, &headers, &[]).unwrap();
    assert_eq!(replay, first);

    let mut check = spawn(command(dir).args(["check", &target]).stdout(Stdio::piped()));
    let mut passed = Vec::new();
    let mut approved = 0;
    for line in BufReader::new(check.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        assert!(!line.contains(SECRET));
        if let Some(id) = line.strip_prefix("approve ") {
            if approved == 0 {
                let canceled = output.next().unwrap().unwrap();
                assert!(canceled.starts_with("pending "));
                assert_ne!(canceled, format!("pending {id}"));
            }
            assert_eq!(output.next().unwrap().unwrap(), format!("pending {id}"));
            writeln!(service.0.stdin.as_mut().unwrap(), "{line}").unwrap();
            approved += 1;
        } else {
            passed.push(line);
        }
    }
    assert!(check.wait().unwrap().success(), "{passed:?}");
    assert_eq!(approved, 2);
    assert_eq!(
        passed,
        ["PASS T-TOOL-10", "PASS T-TOOL-9", "PASS T-TOOL-13"]
    );
    let wrong = run_output(
        command(dir)
            .args(["check", &target])
            .env("ENDPOINT_SECRET", "wrong-secret-of-the-caller"),
    );
    assert!(!wrong.status.success());
    assert!(!String::from_utf8_lossy(&wrong.stderr).contains("wrong-secret-of-the-caller"));
}

#[test]
fn all_scenarios_pass_outside_the_workspace_on_a_loopback_url() {
    outside(false);
}

#[test]
fn all_scenarios_pass_outside_the_workspace_on_a_unix_socket() {
    outside(true);
}

#[test]
fn t_run_8_the_release_exports_the_committed_schema_bytes() {
    let dir = release();
    let dir = dir.path();
    assert!(
        status(
            command(dir)
                .args(["schemas", "release"])
                .env_remove("ENDPOINT_SECRET"),
        )
        .success()
    );
    for file in [BUNDLE_FILE, INDEX_FILE] {
        let committed = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../records/schemas")
            .join(file);
        assert!(fs::read(dir.join("release").join(file)).unwrap() == fs::read(committed).unwrap());
    }
}

#[test]
fn tool_41_requires_a_local_address_and_a_secret() {
    let dir = release();
    for args in [
        ["serve", "0.0.0.0:0"],
        ["check", "http://192.0.2.1:5000"],
        ["check", "relative.sock"],
    ] {
        assert!(!run_output(command(dir.path()).args(args)).status.success());
    }
    assert!(
        !run_output(
            command(dir.path())
                .args(["serve", "127.0.0.1:0"])
                .env_remove("ENDPOINT_SECRET"),
        )
        .status
        .success()
    );
}

#[test]
fn check_rejects_port_zero_before_starting_scenarios() {
    let dir = release();
    let result = run_output(
        command(dir.path())
            .args(["check", "http://127.0.0.1:0"])
            .env_remove("ENDPOINT_SECRET"),
    );
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("nonzero port"), "{error}");
}
