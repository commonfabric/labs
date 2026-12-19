//! Sandbox checks that need the caller's control of the driver or the
//! host's view of a running container (T-TOOL-7, T-TOOL-15).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Instant};

use serde_json::{Value, json};
use support::*;

fn profile() -> Value {
    json!({"providers":[{"name":"sandbox","source":{"built_in":{"provider":"sandbox","settings":{"runtime":"runsc"}}},"trust":"mediator","required":true,"tools":["bash","read_file"]}]})
}

fn script(world: &World, body: &str) -> Command {
    let mut command = driver(world, body, "run");
    command.args(["--profile", "main", "Read the note."]);
    command
}

fn driver(world: &World, body: &str, name: &str) -> Command {
    let path = world.place.home().join("runsc");
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = world.command(name);
    command.env("CF_HARNESS_RUNSC_BINARY", path);
    command
}

#[test]
fn agent_39_children_preserve_hidden_host_paths_across_target_changes() {
    let world = World::new(vec![], profile());
    let mut parent = world.profile.clone();
    parent.child_profiles.push("helper".into());
    parent.loop_tools.push(harness_records::LoopTool::Delegate);
    let harness_records::ProviderSource::BuiltIn { settings, .. } = &mut parent.providers[0].source
    else {
        unreachable!()
    };
    settings.insert("hidden".into(), json!(["/workspace/docs/private"]));
    let root = Path::new(&parent.mounts[0].source);
    fs::create_dir_all(root.join("docs/private/notes")).unwrap();
    fs::create_dir(root.join("public")).unwrap();

    let mut cases = vec![
        ("", vec![], false),
        ("", vec!["/work/docs/private/notes"], false),
        ("docs", vec!["/work/other"], false),
        ("docs/private/notes", vec![], false),
        ("docs", vec!["/work/private"], true),
        ("", vec!["/work/docs"], true),
        ("public", vec![], true),
    ];
    if root.join("docs/PRIVATE").is_dir() {
        cases.push(("docs/PRIVATE", vec![], false));
    }
    for (source, masks, allowed) in cases {
        let mut child = world.profile.clone();
        child.mounts[0].source = root.join(source).display().to_string();
        child.mounts[0].target = "/work".into();
        child.working_directory = "/work".into();
        let harness_records::ProviderSource::BuiltIn { settings, .. } =
            &mut child.providers[0].source
        else {
            unreachable!()
        };
        settings.insert("hidden".into(), json!(masks));
        world.write_named(&[("main", &parent), ("helper", &child)]);
        let mut serving = world.serve();
        let result = serving.client.open(None);
        assert!(serving.end().success());
        if allowed {
            result.unwrap();
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.class.as_str(), "configuration");
            assert_eq!(
                error.field.as_deref(),
                Some("child_profiles.helper.providers")
            );
        }
    }
}

#[test]
fn t_run_15_reports_sandbox_tools_separately_in_both_profiles() {
    let world = World::new(vec![], profile());
    let mut parent = world.profile.clone();
    parent.child_profiles.push("helper".into());
    parent.loop_tools = vec![harness_records::LoopTool::Delegate];
    world.write_named(&[("main", &parent), ("helper", &world.profile)]);
    let printed = world.output("describe", &["--profile", "main"]);
    let description: Value = serde_json::from_slice(&printed.stdout).unwrap();
    assert!(
        description["providers"]
            .as_array()
            .unwrap()
            .contains(&json!("sandbox"))
    );
    let parent = &description["profile"];
    assert_eq!(parent["tools"], json!(["bash", "read_file"]));
    assert_eq!(parent["tools_outside_sandbox"], json!(["delegate"]));
    let helper = &parent["child_profiles"][0];
    assert_eq!(helper["tools_outside_sandbox"], json!(["finish"]));
    assert_eq!(helper["tools"], json!(["bash", "read_file", "finish"]));
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn t_run_13_t_agent_17_a_containment_failure_ends_the_run_before_another_request() {
    let world = World::new(vec![calls("read_file", json!({"path":"note"}))], profile());
    let output = script(
        &world,
        r#"
case " $* " in
  *" run "*) echo "operator-only diagnostic" >&2; exit 128 ;;
  *" state "*) exit 1 ;;
esac"#,
    )
    .output()
    .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains(r#""boundary":"sandbox""#), "{errors}");
    assert!(errors.contains("operator-only diagnostic"), "{errors}");
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn t_tool_7_stdout_cannot_replace_a_missing_result_descriptor() {
    let world = World::new(
        vec![calls("bash", json!({"command":"echo rye"})), says("Done.")],
        profile(),
    );
    world.configure(
        &json!({"command_line":{"surface":"kit","subject":harness_kit::binary::SUBJECT}}),
    );
    let output = script(
        &world,
        r#"
case " $* " in
  *" run "*)
    cat <&3 > "$0.context"
    for id in "$@"; do :; done
    printf '{"version":1,"containerId":"%s","cfcTaint":{"xattrJSON":{}}}\n' "$id"
    echo "untrusted bytes"
    ;;
  *" state "*) exit 1 ;;
esac"#,
    )
    .output()
    .unwrap();
    assert!(
        output.status.success(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    let context: Value =
        serde_json::from_slice(&fs::read(world.place.home().join("runsc.context")).unwrap())
            .unwrap();
    assert_eq!(
        context["runManifest"]["evidence"][0]["influence"]["role"],
        "direct-command"
    );
    assert_eq!(
        context["runManifest"]["conversation"],
        json!({"confidentiality":[],"integrity":[]})
    );
    let requests = world.gateway.recorded();
    let bytes = String::from_utf8_lossy(&requests[1].body);
    assert!(
        bytes.contains("withheld") && !bytes.contains("untrusted bytes"),
        "{bytes}"
    );
}

/// A positive request for tier two is a promise of an installed driver.
/// A build without a store still runs every first-tier check.
fn runsc() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("CF_HARNESS_RUNSC_BINARY") {
        return Some(path.into());
    }
    if let Some(home) = std::env::var_os("CFC_VM_HOME") {
        return Some(Path::new(&home).join("bin/runsc"));
    }
    let home = std::env::var_os("HOME")?;
    let path = Path::new(&home).join(if cfg!(target_os = "macos") {
        "Library/Application Support/cfc-vm/bin/runsc"
    } else {
        ".local/share/runsc-cfc/bin/runsc"
    });
    path.is_file().then_some(path)
}

#[test]
fn htest_14_second_tier_with_runsc() {
    use harness_kit::{
        binary::Binary,
        cli::run_all,
        scenario::{Tier, load_all, scenarios_directory},
    };
    if runsc().is_none() {
        return;
    }
    let all = load_all(&scenarios_directory()).unwrap();
    let second: Vec<_> = all
        .iter()
        .filter(|loaded| loaded.scenario.tier == Tier::Second)
        .collect();
    let result = run_all(&second, &Binary::new(BINARY));
    assert_eq!(result.failed, Vec::new());
    assert_eq!(result.passed.len(), second.len());
}

#[test]
fn t_run_2_t_agent_15_close_destroys_the_container_and_its_child() {
    if runsc().is_none() {
        return;
    }
    let world = World::sandbox(
        vec![calls(
            "bash",
            json!({"command":"sleep 300 & echo $! > ready; wait"}),
        )],
        profile(),
    );
    let marker = Path::new(&world.profile.mounts[0].source).join("ready");
    let mut serving = world.serve();
    let group = serving.child.id();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Start the child.").unwrap();
    // The process lives inside the VM. The file is the guest's signal
    // that its child exists, which the turn-started event cannot attest.
    let start = Instant::now();
    while !marker.exists() {
        assert!(
            start.elapsed() < LIMIT,
            "The guest did not start its child."
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // The host group alone cannot account for processes inside a VM.
    // Query the same container before and after the synchronous close.
    let scratch = fs::read_dir(world.place.home().join("store"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("runsc-"))
        .unwrap()
        .path();
    let id = fs::read_dir(scratch.join("bundles"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let state = || {
        let mut cmd = Command::new(runsc().unwrap());
        cmd.arg("--root")
            .arg(scratch.join("state"))
            .arg("--ignore-cgroups");
        if cfg!(target_os = "linux")
            && !rustix::process::geteuid().is_root()
            && std::env::var_os("CF_HARNESS_RUNSC_BINARY").is_none()
        {
            cmd.arg("--rootless");
        }
        cmd.args(["--network=none", "--overlay2=root:memory", "state"])
            .arg(&id)
            .output()
            .unwrap()
    };
    let before = state();
    assert!(before.status.success(), "{before:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&before.stdout).unwrap()["status"],
        "running"
    );
    let closed = client.raw("close", "session.close", json!({"session":session}));
    assert_eq!(
        closed["result"]["session"]["run"]["status"]["status"], "cancelled",
        "{closed}"
    );
    assert!(!state().status.success());
    let follow = client.follow(&session, 0);
    let events = client.events(&follow, |events| {
        events
            .last()
            .is_some_and(|event| event["kind"] == "session-closed")
    });
    assert_eq!(
        events
            .iter()
            .filter(|e| e["kind"] == "run-cancelled")
            .count(),
        1
    );
    assert!(serving.end().success());
    assert_eq!(harness_kit::binary::processes_of(group).unwrap(), 0);
}

#[test]
fn t_tool_15_commands_and_files_cannot_observe_a_nested_work_root() {
    if runsc().is_none() {
        return;
    }
    let world = World::sandbox(
        vec![
            calls(
                "bash",
                json!({"command":"ls -a; test ! -e records && test ! -e RECORDS && echo isolated"}),
            ),
            calls("read_file", json!({"path":"records/probe"})),
            says("Done."),
        ],
        profile(),
    );
    let work = Path::new(&world.profile.mounts[0].source).join("records");
    fs::create_dir(&work).unwrap();
    fs::set_permissions(&work, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(work.join("probe"), "operator-only bytes").unwrap();
    world.configure(&json!({"work_root":work}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "List the workspace.").unwrap();
    let events = client.after_runs(&session, 1);
    let results: Vec<_> = events
        .iter()
        .filter(|e| e["kind"] == "tool-call-outcome")
        .map(|e| &e["body"]["record"]["outcome"])
        .collect();
    assert_eq!(results.len(), 2, "{events:?}");
    let listing = results[0]["view"]["text"].as_str().unwrap();
    assert!(
        listing.contains("isolated") && !listing.contains("records"),
        "{listing}"
    );
    assert_eq!(results[1]["disposition"]["state"], "refused");
    assert!(
        !String::from_utf8_lossy(&world.gateway.recorded()[2].body).contains("operator-only bytes")
    );
    assert!(serving.end().success());
}

#[test]
fn t_tool_7_losing_the_real_drivers_report_withholds_the_output() {
    let Some(binary) = runsc() else {
        return;
    };
    let world = World::sandbox(
        vec![
            calls(
                "bash",
                json!({"command":"printf '%s-%s\\n' from-the guest > proof; cat proof"}),
            ),
            says("Done."),
        ],
        profile(),
    );
    world.configure(
        &json!({"command_line":{"surface":"kit","subject":harness_kit::binary::SUBJECT}}),
    );
    let mut command = script(
        &world,
        r#"
if [ "$ROOTLESS" = yes ]; then set -- --rootless "$@"; fi
case " $* " in
  *" run "*) exec "$REAL_DRIVER" "$@" 4>"$0.lost" ;;
  *) exec "$REAL_DRIVER" "$@" ;;
esac"#,
    );
    let rootless = cfg!(target_os = "linux")
        && !rustix::process::geteuid().is_root()
        && std::env::var_os("CF_HARNESS_RUNSC_BINARY").is_none();
    let output = command
        .env("REAL_DRIVER", binary)
        .env("ROOTLESS", if rootless { "yes" } else { "no" })
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let record: Value =
        serde_json::from_slice(&fs::read(world.place.home().join("runsc.lost")).unwrap()).unwrap();
    assert_eq!(record["version"], 1);
    assert_eq!(
        fs::read_to_string(Path::new(&world.profile.mounts[0].source).join("proof")).unwrap(),
        "from-the-guest\n"
    );
    let requests = world.gateway.recorded();
    let bytes = String::from_utf8_lossy(&requests[1].body);
    assert!(
        bytes.contains("withheld") && !bytes.contains("from-the-guest"),
        "{bytes}"
    );
}

#[test]
fn t_tool_15_constrained_forwarding_reaches_only_the_selected_loopback_port() {
    use std::net::TcpListener;

    let allowed = TcpListener::bind("127.0.0.1:0").unwrap();
    let denied = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut change = profile();
    change["network"] =
        json!({"posture":"constrained","destinations":[allowed.local_addr().unwrap().to_string()]});
    if cfg!(target_os = "macos") {
        let world = World::new(vec![], change);
        let mut serving = world.serve();
        assert_eq!(
            serving.client.open(None).unwrap_err().class.as_str(),
            "configuration"
        );
        assert!(serving.end().success());
        return;
    }
    if runsc().is_none() {
        return;
    }
    let command = format!(
        "python3 -c 'import socket; print([socket.socket().connect_ex((\"127.0.0.1\",p)) == 0 for p in [{},{}]])'",
        allowed.local_addr().unwrap().port(),
        denied.local_addr().unwrap().port()
    );
    let world = World::sandbox(
        vec![calls("bash", json!({"command":command})), says("Done.")],
        change,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Check the two ports.").unwrap();
    let events = client.after_runs(&session, 1);
    assert!(
        events.iter().any(|event| event
            .pointer("/body/record/outcome/view/text")
            .and_then(Value::as_str)
            .is_some_and(|text| text.contains("[True, False]"))),
        "{events:?}"
    );
    assert!(serving.end().success());
}

#[test]
fn t_run_13_a_sandbox_failure_keeps_the_driver_diagnostic_in_the_export() {
    let world = World::new(vec![calls("read_file", json!({"path":"note"}))], profile());
    let command = driver(
        &world,
        r#"
case " $* " in
  *" run "*) echo "driver-diagnostic-4471" >&2; exit 128 ;;
  *" state "*) exit 1 ;;
esac"#,
        "serve",
    );
    let mut serving = world.serve_command(command);
    let c = &mut serving.client;
    let session = c.open(None).unwrap().session;
    c.say(&session, "Read the note.").unwrap();
    let events = c.after_runs(&session, 1);
    let end = events.last().unwrap();
    assert_eq!(end["kind"], "run-failed");
    assert_eq!(
        end["body"]["report"]["outcome"]["failure"]["boundary"], "sandbox",
        "{end}"
    );
    c.get(&session).unwrap();
    assert!(
        !json!(c.connection.received())
            .to_string()
            .contains("driver-diagnostic-4471")
    );
    let path = world.export_directory("failed");
    let files = c.export(&session, &path);
    assert!(String::from_utf8_lossy(&files["reports.jsonl"]).contains("driver-diagnostic-4471"));
    harness_audit::audit(&path, None).unwrap();
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn a_reused_terminal_rejects_nonpublic_native_output_even_in_observe_mode() {
    let mut settings = profile();
    settings["enforcement"] = json!("observe");
    let step = |command| calls("bash", json!({"command":command,"terminal":"bread"}));
    let world = World::new(vec![step("first"), step("second"), says("Done.")], settings);
    let output = script(
        &world,
        r#"
case " $* " in
  *" run "*)
    for id in "$@"; do :; done
    echo "$id" > "$0.id"
    read -r line || :
    ;;
  *" state "*)
    test -f "$0.id" || exit 1
    echo '{"status":"running"}'
    ;;
  *" exec "*)
    id=$(cat "$0.id")
    if test -f "$0.first"; then
      test "$id" = "$(cat "$0.first")"
      taint='{"confidentiality":[{"user":"baker"}]}'
      echo "private-terminal-data"
      echo "private-terminal-error" >&2
      touch "$0.second"
    else
      echo "$id" > "$0.first"
      taint='{}'
      echo "public-terminal-data"
    fi
    printf '{"version":1,"containerId":"%s","cfcTaint":{"xattrJSON":%s}}\n' "$id" "$taint" >&4
    ;;
  *" delete "*) rm -f "$0.id" ;;
esac"#,
    )
    .output()
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let requests = world.gateway.recorded();
    assert_eq!(requests.len(), 3);
    assert!(world.place.home().join("runsc.second").exists());
    assert!(!world.place.home().join("runsc.id").exists());
    assert!(String::from_utf8_lossy(&requests[1].body).contains("public-terminal-data"));
    assert!(!String::from_utf8_lossy(&requests[2].body).contains("private-terminal-"));
}
