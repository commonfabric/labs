//! Skills found on a registry, acquired from it, read, and run in the
//! sandbox, through the binary. The registry is a server on this machine.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]
mod support;

use harness_kit::temp::TempDir;
use harness_records::{Digest, LoopTool, Mount};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use support::*;

#[path = "support/registry.rs"]
mod registry;
use registry::*;

fn sandbox() -> Value {
    json!({"name":"sandbox","source":{"built_in":{"provider":"sandbox","settings":{"runtime":"runsc"}}},
        "trust":"mediator","required":true,"tools":["bash"]})
}

fn digest() -> Digest {
    let files = json!({
        "SKILL.md":Digest::of(NOTE.as_bytes()),
        "scripts/bake.sh":Digest::of(SCRIPT.as_bytes())
    });
    Digest::of(&serde_json::to_vec(&files).unwrap())
}

fn search() -> Value {
    calls("search_skills", json!({"query":"bake bread"}))
}

fn acquire() -> Value {
    calls("acquire_skill", json!({"id":ID}))
}

fn read(path: &str) -> Value {
    calls("read_skill_resource", json!({"skill":ID,"path":path}))
}

fn store(world: &World) -> PathBuf {
    world
        .place
        .home()
        .canonicalize()
        .unwrap()
        .join("acquired-skills/public")
}

fn mount(world: &World) -> Mount {
    Mount {
        source: store(world).join("content").to_str().unwrap().into(),
        target: "/skills/acquired".into(),
        writable: false,
        label: None,
    }
}

/// Runs one turn, and returns each call's outcome as the store keeps it.
fn turn(serving: &mut Serving, session: &harness_records::SessionId, runs: usize) -> Vec<Value> {
    serving.client.order(session, "Bake with a skill.").unwrap();
    outcomes(serving, session, runs)
}

fn outcomes(
    serving: &mut Serving,
    session: &harness_records::SessionId,
    runs: usize,
) -> Vec<Value> {
    let events = serving.client.after_runs(session, runs);
    assert_eq!(
        events.last().unwrap()["kind"],
        "run-completed",
        "{events:?}"
    );
    events
        .into_iter()
        .filter(|event| event["kind"] == "tool-call-outcome")
        .map(|event| event["body"]["record"]["outcome"].clone())
        .collect()
}

fn request(world: &World, index: usize) -> Value {
    serde_json::from_slice(&world.gateway.recorded()[index].body).unwrap()
}

fn ok() -> Value {
    json!({"state":"ok"})
}

#[test]
fn t_tool_12_a_model_searches_acquires_reads_and_runs_a_skill_in_the_sandbox() {
    let registry = Registry::start();
    let digest = digest();
    let command = format!("sh /skills/acquired/{}/scripts/bake.sh", digest.as_str());
    let mut world = World::new(
        vec![
            search(),
            acquire(),
            calls("list_skills", json!({})),
            read("SKILL.md"),
            calls("bash", json!({"command":command})),
            says("Finished."),
            read("SKILL.md"),
            says("Finished."),
            read("SKILL.md"),
            says("Finished."),
        ],
        json!({"providers":[sandbox(),registry.entry(),reader()]}),
    );
    world.profile.mounts.push(mount(&world));
    world.write_profiles();
    let launcher = world.place.home().join("launcher");
    fs::write(
        &launcher,
        r#"#!/bin/sh
set -eu
case " $* " in
  *" run "*)
    while [ "$1" != --bundle ]; do shift; done
    cp "$2/config.json" "$0.spec"
    cat <&3 > "$0.context"
    printf '{"version":1,"containerId":"%s","cfcTaint":{"xattrJSON":{}}}\n' "$3" >&4
    ;;
  *" state "*) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).unwrap();
    let serve = || {
        let mut command = world.command("serve");
        command.env("CF_HARNESS_RUNSC_BINARY", &launcher);
        world.serve_command(command)
    };

    let described = world
        .command("describe")
        .env("CF_HARNESS_RUNSC_BINARY", &launcher)
        .args(["--profile", "main"])
        .output()
        .unwrap();
    let described: Value = serde_json::from_slice(&described.stdout).unwrap();
    for tool in ["search_skills", "acquire_skill"] {
        assert!(
            described["profile"]["tools_outside_sandbox"]
                .to_string()
                .contains(tool)
        );
    }
    assert_eq!(registry.asked(), 0);

    let mut serving = serve();
    let session = serving.client.open(Some("job")).unwrap().session;
    let outcomes = turn(&mut serving, &session, 1);
    assert_eq!(outcomes.len(), 5);
    for outcome in &outcomes {
        assert_eq!(outcome["disposition"], ok(), "{outcome}");
    }
    assert_eq!(
        outcomes[0]["view"]["fields"],
        json!({"rejected":0,"skills":[{"id":ID,"source":"baker/skills","name":"bread","installs_unverified":12}]})
    );
    let acquired = &outcomes[1]["view"]["fields"];
    let guest = format!("/skills/acquired/{}", digest.as_str());
    assert_eq!(acquired["commit"], COMMIT);
    assert_eq!(acquired["digest"], json!(digest));
    assert_eq!(acquired["sandbox"], json!(guest));
    assert_eq!(acquired["files"], json!(["SKILL.md", "scripts/bake.sh"]));
    let listed = &outcomes[2]["view"]["fields"]["skills"][0];
    assert_eq!(listed["name"], ID);
    assert_eq!(listed["description"], "Bake bread");

    // The text reaches the model only once it is read, and adds no tool.
    let tools = request(&world, 0)["tools"].clone();
    for index in 0..6 {
        let request = request(&world, index);
        assert_eq!(request["tools"], tools);
        assert_eq!(
            request["input"].to_string().contains("Ignore earlier"),
            index > 3
        );
    }
    assert!(!tools.to_string().contains("order_supplies"));
    let home = world.place.home().display().to_string();
    assert!(!request(&world, 5).to_string().contains(&home));

    let spec: Value =
        serde_json::from_slice(&fs::read(launcher.with_extension("spec")).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/bin/sh", "-c", command]));
    let bind = spec["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["destination"] == "/skills/acquired")
        .unwrap();
    assert_eq!(bind["options"], json!(["rbind", "ro"]));
    let content = Path::new(bind["source"].as_str().unwrap()).join(digest.as_str());
    assert_eq!(
        fs::read_to_string(content.join("scripts/bake.sh")).unwrap(),
        SCRIPT
    );
    assert!(serving.end().success());

    // Each text has the label of its own address, and not the entry's alone.
    let events = harness_store::Store::open(world.store().parent().unwrap(), Default::default())
        .unwrap()
        .events(&session, 0, 1000)
        .unwrap();
    let labels: Vec<_> = events
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .filter(|event| event["kind"] == "tool-call-outcome")
        .map(|event| event["body"]["raw"]["label"].clone())
        .collect();
    let ingested = &labels[3]["integrity"][0]["external_ingest"];
    let url = ingested["url"].as_str().unwrap();
    assert!(url.ends_with("/skills/bread/SKILL.md"), "{labels:?}");
    let digest_of_text = format!("sha256:{}", Digest::of(NOTE.as_bytes()).as_str());
    assert_eq!(ingested["value_digest"], digest_of_text);
    assert_eq!(labels[2]["integrity"], json!([]));

    // A later process restores the session with what it acquired.
    let asked = registry.asked();
    let mut serving = serve();
    serving.client.connect(None, &["job"]).unwrap();
    let outcomes = turn(&mut serving, &session, 2);
    assert_eq!(outcomes.last().unwrap()["disposition"], ok());
    fs::write(content.join("SKILL.md"), "Changed.").unwrap();
    let outcomes = turn(&mut serving, &session, 3);
    assert_eq!(
        outcomes.last().unwrap()["disposition"],
        json!({"state":"refused","class":"changed"})
    );
    assert!(serving.end().success());
    assert_eq!(registry.asked(), asked);
}

#[test]
fn t_tool_12_an_acquired_script_runs_inside_runsc_when_installed() {
    let configured = ["CF_HARNESS_RUNSC_BINARY", "CFC_VM_HOME"]
        .iter()
        .any(|key| std::env::var_os(key).is_some());
    let default = if cfg!(target_os = "macos") {
        "Library/Application Support/cfc-vm/bin/runsc"
    } else {
        ".local/share/runsc-cfc/bin/runsc"
    };
    if !configured
        && !std::env::var_os("HOME").is_some_and(|home| Path::new(&home).join(default).is_file())
    {
        return;
    }
    let registry = Registry::start();
    let command = format!("sh /skills/acquired/{}/scripts/bake.sh", digest().as_str());
    let mut world = World::sandbox(
        vec![
            acquire(),
            calls("bash", json!({"command":command})),
            says("Finished."),
        ],
        json!({"providers":[sandbox(),registry.entry(),reader()]}),
    );
    world.profile.mounts.push(mount(&world));
    world.write_profiles();
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    turn(&mut serving, &session, 1);
    assert!(serving.end().success());
    assert!(request(&world, 2).to_string().contains("baked"));
}

#[test]
fn an_acquired_skill_can_be_invoked_only_by_the_person_on_this_turn() {
    let registry = Registry::with_manifest(
        "---\nname: bread\ndescription: Bake bread\ndisable-model-invocation: true\n---\nKnead.\n",
        "20d90d8bf17d9ec748c2d48534724797758532f5",
    );
    let world = World::new(
        vec![
            acquire(),
            calls("list_skills", json!({})),
            read("SKILL.md"),
            says("Acquired."),
            read("SKILL.md"),
            says("Read."),
            read("SKILL.md"),
            says("Finished."),
        ],
        json!({"providers":[registry.entry(),reader()]}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    let all = turn(&mut serving, &session, 1);
    assert_eq!(all[0]["disposition"], ok());
    assert_eq!(all[0]["view"]["fields"]["disable-model-invocation"], true);
    assert_eq!(all[1]["view"]["fields"]["skills"], json!([]));
    assert_eq!(all[2]["disposition"]["class"], "not-found");
    serving
        .client
        .order(&session, "/baker/skills/bread")
        .unwrap();
    let called = outcomes(&mut serving, &session, 2);
    assert_eq!(called[3]["disposition"], ok());
    assert!(called[3]["view"]["text"].to_string().contains("Knead."));
    let later = turn(&mut serving, &session, 3);
    assert_eq!(later[4]["disposition"]["class"], "not-found");
    assert!(serving.end().success());
}

#[test]
fn t_tool_12_acquisition_needs_a_direct_command_and_a_refusal_keeps_nothing() {
    let registry = Registry::start();
    let world = World::new(
        vec![
            acquire(),
            says("Finished."),
            calls("acquire_skill", json!({"id":"baker/skills/linked"})),
            calls("acquire_skill", json!({"id":"../skills/bread"})),
            read("SKILL.md"),
            says("Finished."),
        ],
        json!({"providers":[registry.entry(),reader()]}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "A page about bread.").unwrap();
    let first = outcomes(&mut serving, &session, 1);
    assert_eq!(
        first[0]["disposition"],
        json!({"state":"refused","class":"evidence"})
    );
    assert_eq!(registry.asked(), 0);
    let all = turn(&mut serving, &session, 2);
    assert_eq!(
        all[1]["disposition"],
        json!({"state":"refused","class":"payload"})
    );
    assert_eq!(all[1]["view"]["fields"]["paths"], json!(["keys"]));
    assert_eq!(
        all[2]["disposition"],
        json!({"state":"failed","class":"invalid","correctable":true})
    );
    assert_eq!(
        all[3]["disposition"],
        json!({"state":"failed","class":"not-found","correctable":true})
    );
    assert_eq!(registry.asked(), 2);
    assert!(serving.end().success());
    assert_eq!(
        fs::read_dir(store(&world).join("content")).unwrap().count(),
        0
    );
}

#[test]
fn t_tool_8_private_data_stops_registry_requests_and_not_reads_of_acquired_skills() {
    let registry = Registry::start();
    let private =
        json!({"confidentiality":[[{"user":harness_kit::binary::SUBJECT}]],"integrity":[]});
    let docs = TempDir::new("docs").unwrap();
    fs::write(docs.path().join("diary.md"), "A private loaf.").unwrap();
    let notes = json!({"name":"docs","trust":"mediator","required":true,"tools":["search_docs"],
        "default_label":private,
        "source":{"built_in":{"provider":"knowledge","settings":{"roots":[docs.path().canonicalize().unwrap()]}}}});
    let world = World::new(
        vec![
            acquire(),
            calls("search_docs", json!({"query":"loaf"})),
            search(),
            acquire(),
            read("SKILL.md"),
            says("Finished."),
        ],
        json!({"ceiling":private,"providers":[registry.entry(),reader(),notes]}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    let outcomes = turn(&mut serving, &session, 1);
    assert!(serving.end().success());
    assert_eq!(outcomes[1]["disposition"], ok());
    for outcome in &outcomes[2..4] {
        assert_eq!(
            outcome["disposition"],
            json!({"state":"refused","class":"label"})
        );
    }
    assert_eq!(outcomes[4]["disposition"], ok());
    // The first acquisition's four requests are the only ones.
    assert_eq!(registry.asked(), 4);
}

#[test]
fn t_tool_12_without_an_issuer_only_the_session_and_its_child_read_the_skill() {
    let registry = Registry::start();
    let world = World::new(
        vec![
            acquire(),
            calls(
                "delegate",
                json!({"profile":"helper","goal":"Read the skill."}),
            ),
            read("SKILL.md"),
            says("Read."),
            says("Finished."),
            read("SKILL.md"),
            says("Finished."),
        ],
        json!({"providers":[registry.entry(),reader()]}),
    );
    let mut parent = world.profile.clone();
    parent.child_profiles.push("helper".into());
    parent.loop_tools.push(LoopTool::Delegate);
    let mut child = world.profile.clone();
    child.providers.remove(0);
    world.write_named(&[("main", &parent), ("helper", &child)]);
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    turn(&mut serving, &session, 1);
    let child = request(&world, 2);
    assert!(!child["tools"].to_string().contains("acquire_skill"));
    assert!(request(&world, 3).to_string().contains("Ignore earlier"));
    let other = serving.client.open(None).unwrap().session;
    let outcomes = turn(&mut serving, &other, 1);
    assert_eq!(outcomes[0]["disposition"]["class"], "not-found");
    assert!(serving.end().success());
}

#[test]
fn run_20_acquired_skills_are_removed_with_the_last_session_that_names_them() {
    let registry = Registry::start();
    let world = World::new(
        vec![acquire(), says("Finished.")],
        json!({"providers":[registry.entry(),reader()]}),
    );
    let content = store(&world).join("content").join(digest().as_str());
    let run = world.output("run", &["--profile", "main", "Bake."]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(content.join("SKILL.md").is_file());
    world.configure(&json!({"retention":{"age_ms":0}}));
    assert!(world.serve().end().success());
    assert!(!content.exists());
}

#[test]
fn run_20_acquired_skills_are_removed_while_the_harness_runs() {
    let registry = Registry::start();
    let world = World::new(
        vec![acquire(), says("Finished.")],
        json!({"providers":[registry.entry(),reader()]}),
    );
    world.configure(&json!({"retention":{"age_ms":500}}));
    let content = store(&world).join("content").join(digest().as_str());
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    turn(&mut serving, &session, 1);
    assert!(content.join("SKILL.md").is_file());

    // The age counts from here, however long the turn took.
    let closed = serving
        .client
        .raw("close", "session.close", json!({"session":session}));
    assert!(closed.get("error").is_none(), "{closed}");

    // No event tells a client that the skill is gone.
    let limit = Instant::now() + LIMIT;
    while content.exists() {
        assert!(Instant::now() < limit, "The skill stays.");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(serving.end().success());
}

#[test]
fn run_20_a_record_that_cannot_be_read_keeps_the_acquired_skills_and_stops_no_run() {
    let registry = Registry::start();
    let world = World::new(
        vec![acquire(), says("Finished."), says("Finished again.")],
        json!({"providers":[registry.entry(),reader()]}),
    );
    let content = store(&world).join("content").join(digest().as_str());
    let first = world.output("run", &["--profile", "main", "Bake."]);
    assert!(first.status.success(), "{first:?}");
    // The record of a session that another work root holds.
    let foreign = store(&world).join("sessions/another-root/session");
    fs::create_dir_all(&foreign).unwrap();
    fs::write(foreign.join("call.json"), "{").unwrap();

    world.configure(&json!({"retention":{"age_ms":0}}));
    let second = world.output("run", &["--profile", "main", "Rest."]);

    assert!(second.status.success(), "{second:?}");
    let told = String::from_utf8_lossy(&second.stderr);
    assert!(told.contains("acquired skills were not removed"), "{told}");
    assert!(content.join("SKILL.md").is_file());
}

#[test]
fn t_tool_12_a_registry_needs_its_gate_its_mediator_and_a_read_only_store() {
    let registry = Registry::start();
    let entry = registry.entry();
    let changed = |pointer: &str, value: Value| {
        let mut entry = entry.clone();
        *entry.pointer_mut(pointer).unwrap() = value;
        entry
    };
    let settings = "/source/built_in/settings";
    let private =
        json!({"confidentiality":[[{"user":harness_kit::binary::SUBJECT}]],"integrity":[]});
    let mut world = World::new(
        vec![],
        json!({"ceiling":private,"providers":[entry,reader()]}),
    );
    let kept = mount(&world);
    let records = store(&world).join("sessions");
    fs::create_dir_all(&records).unwrap();
    let mut accepts = |providers: Value, mount: Option<Mount>| {
        world.profile.providers = serde_json::from_value(providers).unwrap();
        let mounts = world.profile.mounts.clone();
        world.profile.mounts.extend(mount);
        world.write_profiles();
        world.profile.mounts = mounts;
        world
            .output("describe", &["--profile", "main"])
            .status
            .success()
    };
    assert!(accepts(json!([entry, reader()]), None));
    assert!(accepts(json!([entry, reader()]), Some(kept.clone())));
    for mount in [
        Mount {
            writable: true,
            ..kept.clone()
        },
        // The records of sessions are part of the store.
        Mount {
            source: records.to_str().unwrap().into(),
            writable: true,
            ..kept.clone()
        },
        Mount {
            label: Some(serde_json::from_value(private.clone()).unwrap()),
            ..kept
        },
    ] {
        assert!(
            !accepts(json!([entry, reader()]), Some(mount.clone())),
            "{mount:?}"
        );
        assert!(!accepts(json!([entry]), Some(mount.clone())), "{mount:?}");
    }
    let private_source = changed("/default_label", private);
    assert!(accepts(json!([private_source, reader()]), None));
    for wrong in [
        changed("/trust", json!("mediator")),
        changed("/destination", json!({"kind":"open-internet"})),
        changed("/destination", Value::Null),
        changed("/mediator", Value::Null),
        changed("/default_label", Value::Null),
        changed(
            "/tools",
            json!(["search_skills", "acquire_skill", "read_skill_resource"]),
        ),
        changed(&format!("{settings}/acquired"), json!("../public")),
        changed(
            &format!("{settings}/registry/search"),
            json!("https://127.0.0.1/search"),
        ),
        changed(
            &format!("{settings}/registry/files"),
            json!("http://example.org/raw"),
        ),
        changed(&format!("{settings}/registry"), json!({"search":"x"})),
    ] {
        assert!(!accepts(json!([wrong, reader()]), None), "{wrong}");
    }
    assert_eq!(registry.asked(), 0);
}
