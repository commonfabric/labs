//! Mount admission and provider behavior without a running container.

use std::{fs, os::unix::fs::symlink};

use harness_loop::{Files, Progress};
use harness_records::{Digest, FileRef, Mount, SnapshotProfile};
use serde_json::json;
use tempfile::TempDir;

use super::*;

fn fixture() -> (TempDir, SnapshotProfile) {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().canonicalize().unwrap().join("repo");
    fs::create_dir_all(repo.join("secret")).unwrap();
    fs::create_dir(root.path().join("work")).unwrap();
    let mut profile: SnapshotProfile =
        serde_json::from_str(include_str!("../../kit/scenarios/profiles/child.json")).unwrap();
    profile.mounts[0].source = repo.display().to_string();
    (root, profile)
}

fn reject_overlap(source: &str, target: &str) {
    let (root, mut profile) = fixture();
    let repo = Path::new(&profile.mounts[0].source);
    profile.mounts.push(Mount {
        source: repo.join(source).display().to_string(),
        target: target.into(),
        writable: false,
        label: Some(
            serde_json::from_value(json!({
                "confidentiality":[[{"user":"did:key:z6MkAda"}]], "integrity":[]
            }))
            .unwrap(),
        ),
    });
    for _ in 0..2 {
        let opened = Mounts::open(&profile, &root.path().join("work"), &[]);
        for path in ["/workspace/secret/note", "/workspace/SECRET/note"] {
            for write in [false, true] {
                assert!(
                    opened
                        .as_ref()
                        .ok()
                        .and_then(|m| m.file(path, write))
                        .is_none(),
                    "{path}, write={write}"
                );
            }
        }
        assert!(matches!(
            opened,
            Err(Fault {
                boundary: Boundary::Configuration,
                ..
            })
        ));
        profile.mounts.reverse();
    }
}

#[test]
fn tool_21_rejects_overlapping_sources_at_separate_targets() {
    reject_overlap("secret", "/private");
    reject_overlap("", "/copy");
}

#[test]
fn tool_23_rejects_shadowed_sources_before_case_variant_access() {
    reject_overlap("secret", "/workspace/secret");
    let (root, _) = fixture();
    if root.path().join("repo/SECRET").is_dir() {
        reject_overlap("SECRET", "/workspace/secret");
    }
}

#[test]
fn tool_21_disjoint_sources_keep_their_own_write_permissions() {
    let (root, mut profile) = fixture();
    let other = root.path().canonicalize().unwrap().join("repo-copy");
    fs::create_dir(&other).unwrap();
    profile.mounts.push(Mount {
        source: other.display().to_string(),
        target: "/copy".into(),
        writable: false,
        label: None,
    });
    let mounts = Mounts::open(&profile, &root.path().join("work"), &[]).unwrap();
    assert!(mounts.file("/workspace/note", true).is_some());
    assert!(mounts.file("/copy/note", false).is_some());
    assert!(mounts.file("/copy/note", true).is_none());
}

#[test]
fn tool_24_checks_each_mask_component_again_before_binding() {
    let (root, profile) = fixture();
    let work = root.path().join("work");
    let hidden = ["/workspace/docs/note".into()];
    let mounts = Mounts::open(&profile, &work, &hidden).unwrap();
    let repo = root.path().join("repo");
    fs::write(repo.join("secret/note"), "note").unwrap();
    symlink("secret", repo.join("docs")).unwrap();
    assert_eq!(
        mounts.binds().unwrap_err().boundary,
        Boundary::Configuration
    );
    assert!(Mounts::open(&profile, &work, &hidden).is_err());
}

#[test]
fn tool_24_projected_parents_have_room_for_siblings() {
    let (root, profile) = fixture();
    let mounts = Mounts::open(
        &profile,
        &root.path().join("work"),
        &["/workspace/secret".into()],
    )
    .unwrap();
    let binds = mounts.binds().unwrap();
    assert_eq!(binds[0]["type"], "tmpfs");
    assert!(
        binds[0]["options"]
            .as_array()
            .unwrap()
            .contains(&json!("size=1m"))
    );
}

async fn opened() -> (TempDir, Sandbox) {
    let (root, profile) = fixture();
    let config = profile.clone().map_secrets(|_| unreachable!());
    let sandbox = Sandbox::new(&config.providers[0], &root.path().join("work")).unwrap();
    sandbox
        .open(Opening {
            session: &"one".into(),
            profile: &profile,
            entry: &profile.providers[0],
            workspace: &profile.mounts[0].source,
            parent: None,
        })
        .await
        .unwrap();
    (root, sandbox)
}

#[tokio::test]
async fn tool_10_health_is_available_while_the_driver_is_busy() {
    let (_root, sandbox) = opened().await;
    let before = sandbox.health().await;
    let opened = sandbox.session.lock().unwrap().opened.clone().unwrap();
    let _busy = opened.driver.lock().await;
    tokio::select! {
        biased;
        health = sandbox.health() => assert_eq!(health, before),
        () = std::future::ready(()) => panic!("Health waited for the driver."),
    }
}

struct Unused;

impl Progress for Unused {
    fn report(&self, _: &str) {
        unreachable!()
    }
}

impl Files for Unused {
    fn put(&self, _: Vec<u8>, _: Option<String>) -> BoxFuture<'_, Result<FileRef, Fault>> {
        unreachable!()
    }
    fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
        unreachable!()
    }
}

#[tokio::test]
async fn agent_18_a_call_canceled_before_the_driver_runs_returns_a_fault() {
    let (_root, sandbox) = opened().await;
    let canceled = Canceled::new();
    canceled.cancel();
    let result = sandbox
        .invoke(Call {
            observations: None,
            ifc: None,
            context: &serde_json::from_str(include_str!(
                "../../records/examples/CallContext.read.json"
            ))
            .unwrap(),
            tool: &ToolName::new("read_file").unwrap(),
            input: &json!({"path":"note"}),
            references: &[],
            canceled: &canceled,
            files: &Unused,
            progress: &Unused,
        })
        .await;
    assert_eq!(result.unwrap_err(), fault("Sandbox call canceled."));
}

#[tokio::test]
async fn a_sandbox_never_receives_an_input_above_the_run_bound() {
    let (_root, sandbox) = opened().await;
    let mut context: harness_records::CallContext =
        serde_json::from_str(include_str!("../../records/examples/CallContext.read.json")).unwrap();
    context.conversation = std::mem::take(&mut context.ceiling);
    let result = sandbox
        .invoke(Call {
            observations: None,
            ifc: None,
            context: &context,
            tool: &ToolName::new("bash").unwrap(),
            input: &json!({"command":"pwd"}),
            references: &[],
            canceled: &Canceled::new(),
            files: &Unused,
            progress: &Unused,
        })
        .await
        .unwrap();
    assert_eq!(result, tools::Refusal::Label.outcome());
}

#[test]
fn sandbox_refusals_identify_the_failed_check() {
    use harness_records::EnforcementMode::{EnforceStrict, Observe};
    use tools::Refusal;
    let terminal = driver::terminal_refusal(EnforceStrict, false, 0, false).unwrap();
    let limit = driver::terminal_refusal(Observe, false, 8, false).unwrap();
    assert!(driver::terminal_refusal(Observe, false, 8, true).is_none());
    assert!(driver::terminal_refusal(Observe, false, 7, false).is_none());
    assert!(matches!(
        driver::terminal_refusal(Observe, true, 0, false),
        Some(Refusal::Terminal)
    ));
    for (reason, class, detail) in [
        (Refusal::Path, "invalid", "path"),
        (Refusal::Command, "invalid", "command"),
        (Refusal::TerminalName, "invalid", "terminal name"),
        (terminal, "unsupported", "named terminals"),
        (limit, "limit", "eight"),
        (Refusal::Label, "label", "input label"),
        (Refusal::Attestation, "evidence", "attest"),
    ] {
        let value = serde_json::to_value(reason.outcome()).unwrap();
        assert_eq!(value["disposition"]["class"], class);
        assert!(
            value["view"]["text"][0]["text"]
                .as_str()
                .unwrap()
                .contains(detail)
        );
    }
}

#[test]
fn a_mounted_label_must_fit_both_the_session_and_the_network_destination() {
    let (root, mut profile) = fixture();
    let context: harness_records::CallContext =
        serde_json::from_str(include_str!("../../records/examples/CallContext.read.json")).unwrap();
    profile.mounts[0].label = Some(context.ceiling.clone());
    let mounts = Mounts::open(&profile, &root.path().join("work"), &[]).unwrap();
    let request = Request::new("bash", &json!({"command":"pwd"}), &context, &mounts).unwrap();
    let public = Label::default();
    assert!(context.conversation.is_public());
    assert!(!cfc::admits(
        &request.label,
        &context.ceiling,
        Some(&public)
    ));
    assert!(!cfc::admits(
        &request.label,
        &public,
        Some(&context.ceiling)
    ));
    assert!(cfc::admits(
        &request.label,
        &context.ceiling,
        Some(&context.ceiling)
    ));
    assert!(cfc::admits(&request.label, &context.ceiling, None));
}

#[test]
fn a_rejected_sandbox_request_identifies_the_input_before_any_process_starts() {
    use tools::Refusal;
    let (root, profile) = fixture();
    let context: harness_records::CallContext =
        serde_json::from_str(include_str!("../../records/examples/CallContext.read.json")).unwrap();
    let mounts = Mounts::open(&profile, &root.path().join("work"), &[]).unwrap();
    let request = |tool, input: serde_json::Value| Request::new(tool, &input, &context, &mounts);
    for input in [json!({}), json!({"command":"echo\0pwd"})] {
        assert!(matches!(request("bash", input), Err(Refusal::Command)));
    }
    for name in ["", ".shell", "a/b", "too-long-for-a-terminal-name-of-32"] {
        assert!(matches!(
            request("bash", json!({"command":"pwd","terminal":name})),
            Err(Refusal::TerminalName)
        ));
    }
    let terminal = request("bash", json!({"command":"pwd","terminal":"shell.1"})).unwrap();
    assert_eq!(terminal.terminal.as_deref(), Some("shell.1"));
    for path in ["/outside", "/workspace/../other"] {
        assert!(matches!(
            request("read_file", json!({"path":path})),
            Err(Refusal::Path)
        ));
    }
    let file = request("read_file", json!({"path":"/workspace/notes.txt"})).unwrap();
    assert_eq!(file.args.last().unwrap(), "/workspace/notes.txt");
}
