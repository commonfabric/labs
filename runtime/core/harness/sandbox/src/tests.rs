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
            hops: 0,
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
async fn a_network_call_reports_its_conversation_to_the_gate() {
    let (_root, sandbox) = opened().await;
    let mut context: harness_records::CallContext =
        serde_json::from_str(include_str!("../../records/examples/CallContext.read.json")).unwrap();
    context.conversation = std::mem::take(&mut context.ceiling);
    let inputs = sandbox
        .call_inputs(
            &ToolName::new("bash").unwrap(),
            &json!({"command":"pwd"}),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(inputs, Some(context.conversation));
}

#[test]
fn a_shell_reports_mounted_labels_to_the_network_gate() {
    let (root, mut profile) = fixture();
    let context: harness_records::CallContext =
        serde_json::from_str(include_str!("../../records/examples/CallContext.read.json")).unwrap();
    profile.mounts[0].label = Some(context.ceiling.clone());
    let mounts = Mounts::open(&profile, &root.path().join("work"), &[]).unwrap();
    let request = Request::new("bash", &json!({"command":"pwd"}), &context, &mounts).unwrap();
    assert!(context.conversation.is_public());
    assert_eq!(request.label, context.ceiling);
    let gate = harness_records::Leaving {
        to: harness_records::Recipient::Everyone,
        changes: true,
    };
    assert_eq!(
        gate.may_leave(Some(&request.label), &[], None),
        Err(commonfabric_core_kernel::Check::Readers)
    );
}

#[test]
fn a_transfer_from_a_file_uses_just_its_mount_while_a_terminal_sees_both() {
    let (root, mut profile) = fixture();
    let context: harness_records::CallContext =
        serde_json::from_str(include_str!("../../records/examples/CallContext.read.json")).unwrap();
    let other = root.path().canonicalize().unwrap().join("other");
    fs::create_dir(&other).unwrap();
    profile.mounts.push(Mount {
        source: other.display().to_string(),
        target: "/other".into(),
        writable: false,
        label: Some(context.ceiling.clone()),
    });
    let mounts = Mounts::open(&profile, &root.path().join("work"), &[]).unwrap();
    for (tool, path, expected) in [
        ("read_file", "/other/note", &context.ceiling),
        ("view_image", "/other/image", &context.ceiling),
        ("write_file", "/workspace/note", &context.conversation),
    ] {
        let input = json!({"path":path});
        let request = Request::new(tool, &input, &context, &mounts).unwrap();
        assert_eq!(&request.label, expected);
        assert_eq!(request.args.last().unwrap(), path);
        assert_eq!(
            serde_json::from_slice::<Value>(&request.stdin).unwrap(),
            input
        );
    }
    assert!(
        Request::new(
            "edit_file",
            &json!({"path":"/other/note"}),
            &context,
            &mounts
        )
        .is_none()
    );
    let named = json!({"terminal":"one","command":"pwd"});
    let request = Request::new("bash", &named, &context, &mounts).unwrap();
    assert_eq!(request.terminal.as_deref(), Some("one"));
    assert_eq!(request.label, context.ceiling);
    let invalid = json!({"terminal":"../two","command":"pwd"});
    assert!(Request::new("bash", &invalid, &context, &mounts).is_none());
}

#[test]
fn a_transfer_from_a_networked_shell_is_described_as_an_outside_change() {
    use harness_records::ToolEffect;
    for (network, expected) in [(false, ToolEffect::Change), (true, ToolEffect::External)] {
        let tool = tools::describe(&ToolName::new("bash").unwrap(), network, true).unwrap();
        assert_eq!(tool.descriptor.effect, expected);
        assert!(tool.descriptor.input_schema["properties"]["terminal"].is_object());
    }
}
