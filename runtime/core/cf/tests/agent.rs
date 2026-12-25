//! Runs `cf agent` against a listener with a stock request queue. Only a
//! deployment that registers a queue has requests, so the test serves one.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../server/tests/support/installed.rs"]
mod installed;
#[path = "../../server/tests/support/request_queue.rs"]
mod request_queue;

use std::{
    fs, os::unix::fs::PermissionsExt, path::Path, process::Command, sync::Arc, time::Duration,
};

use commonfabric_core_client::{
    Address, Client, Credentials, Entity, FollowHandle, Journal, Read, TypedEdit, TypedValue, at,
    parse_lenient,
};
use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_ir::plan::executable_hash;
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_server::{
    auth::Auth,
    connectors::{Harness, Registry, SinkBinding},
    directory::{Directory, system::HOME_ROOT},
    http::serve,
};
use request_queue::*;
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};

const LIMIT: Duration = Duration::from_secs(60);

/// Every reader of `asked` sees one agent request for each task.
const SOURCE: &str = r#"import { agent, handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { tasks: Default<{ text: string }[], []> }
const add = handler<{ text: string }, State>(({ text }, s) => { s.tasks.push({ text }); });
export const Work = pattern((s: PatternState<State>) => ({
  add: add(s),
  asked: s.tasks.map((task) => {
    const answer = agent<{ answer: string }>({ prompt: ["Summarize", task.text], ceiling: [] });
    return { pending: answer.pending };
  }),
}));"#;

struct Cli {
    dir: std::path::PathBuf,
    server: String,
}

impl Cli {
    /// Runs `cf agent` as the person whose seed repeats `person`.
    fn run(&self, person: u8, args: &[&str], code: i32) -> Value {
        self.run_as(person, &[], args, code)
    }

    /// Runs `cf agent` with the global options `session`.
    fn run_as(&self, person: u8, session: &[&str], args: &[&str], code: i32) -> Value {
        let seed = self.dir.join(format!("seed-{person}"));
        fs::write(&seed, [person; 32]).unwrap();
        fs::set_permissions(&seed, fs::Permissions::from_mode(0o600)).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_cf"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("CF_") {
                command.env_remove(name);
            }
        }
        let output = command
            .env("HOME", &self.dir)
            .args(["--server", &self.server, "--key"])
            .arg(&seed)
            .args(["--deployment", key(99).did().as_str(), "--journal-dir"])
            .arg(self.dir.join(format!("cf-journal-{person}")))
            .args(session)
            .arg("agent")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(code),
            "{args:?} {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

async fn connect(dir: &Path, server: &str, signer: u8) -> Client {
    bounded(dir, server, signer, &[]).await
}

/// Connects a worker of person 1, as the harness does. Not everyone can read
/// the queue's space, so it reads there as the person, and writes with a
/// public bound on a session of its own.
async fn working(dir: &Path, server: &str, signer: u8) -> Client {
    let mut worker = bounded(dir, server, signer, &[1]).await;
    let writer = connect(dir, server, signer).await;
    worker.submit_through(Some(writer)).unwrap();
    worker
}

/// Connects an agent whose reads are bounded to the labels of `readers`.
async fn bounded(dir: &Path, server: &str, signer: u8, readers: &[u8]) -> Client {
    let now = commonfabric_core_client::now();
    let chain = if signer == 1 {
        vec![]
    } else {
        vec![
            Delegation::issue(
                &key(1),
                key(signer).did().clone(),
                Some(key(99).did().clone()),
                Kind::ActsFor,
                Scope::ALL,
                now - 1000,
                Some(now + 600_000),
            )
            .unwrap(),
        ]
    };
    Client::connect(
        server,
        Arc::new(Credentials {
            signer: key(signer),
            chain,
            scope: (signer != 1).then(|| Scope {
                reads: Some(readers.iter().map(|&n| key(n).did().clone()).collect()),
                ..Scope::ALL
            }),
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.join(format!("journal-{signer}-{readers:?}"))),
        None,
    )
    .await
    .unwrap()
}

async fn commits(client: &mut Client, target: &Address, args: Value) {
    let id = commonfabric_core_client::random().unwrap();
    let reply = client
        .call(target, args, id, &mut |_| Ok(false))
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{target} {reply}");
}

/// Waits until the home lists requests with exactly these statuses.
async fn listed(runs: &mut FollowHandle, expected: &[&str]) {
    timeout(LIMIT, async {
        loop {
            let delivery = runs.next().await.unwrap();
            for edit in delivery.changes.into_values().flatten() {
                let TypedEdit::Update(row) = edit else {
                    continue;
                };
                let Some(TypedValue::Array(rows)) = &row.fields[0].value else {
                    continue;
                };
                // The record's fields are queue, requestId, space and status.
                const STATUSES: [&str; 4] = ["canceled", "claimed", "completed", "pending"];
                let statuses: Vec<_> = rows
                    .iter()
                    .map(|run| match run {
                        Some(TypedValue::Record(run)) => match &run[&3] {
                            TypedValue::Enum(status) => STATUSES[*status as usize],
                            status => panic!("{status:?}"),
                        },
                        _ => panic!("{run:?}"),
                    })
                    .collect();
                if statuses == expected {
                    return;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("The home never listed {expected:?}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_commands_list_show_cancel_and_remove_requests() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("public")).unwrap();
    let (plan, lineage) = install_work(dir, SOURCE);
    let instance = install_queue(dir);
    home(dir);
    installed::create(dir, 4, &key(4), &HOME_ROOT.plan);
    let spec = SinkSpec {
        repeatable: false,
        integrity: vec![IntegrityAtom::PolicyCertified {
            policy_id: "harness".into(),
            enforcer: None,
        }],
        ..spec()
    };
    let mut registry = Registry::default();
    registry
        .register_harness(
            spec,
            Harness::new(instance, [installed::id(2)].into()),
            vec![SinkBinding {
                plan: executable_hash(&plan).unwrap(),
                effect: *plan.effects.keys().next().unwrap(),
                name: "harness".into(),
                site: SITE,
                grant: GRANT,
                lifetime: Duration::from_secs(600),
                demand_installer: None,
            }],
        )
        .unwrap();
    let directory =
        Directory::with_effects(&dir.join("spaces"), Default::default(), Arc::new(registry))
            .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(
        listener,
        dir.join("public"),
        Auth::new(key(99), Default::default())
            .unwrap()
            .with_system_patterns(),
        directory,
        Default::default(),
        async {
            let _ = done.await;
        },
    ));
    let cli = Cli {
        dir: dir.into(),
        server: format!("ws://{address}"),
    };
    let mut owner = connect(dir, &cli.server, 1).await;
    let space = parse_lenient(&format!("cf://{address}/{}", key(10).did()), None).unwrap();
    let base = owner.home_address().unwrap();

    // Without a home there is nothing to list, but a queue can be named.
    let queue = at(&space, Entity::Row(instance), vec![]).unwrap();
    let named = queue.to_string();
    cli.run(1, &["ls"], 2);
    assert_eq!(
        cli.run(1, &["ls", "--queue", &named], 0)["requests"],
        json!([])
    );

    let slot = HOME_ROOT
        .compiled
        .updated_lock
        .principal_input("owner")
        .unwrap();
    for (target, lineage, bindings) in [
        (
            &base,
            &HOME_ROOT.compiled.updated_lock.lineage,
            json!({slot.to_string():key(1).did().as_str()}),
        ),
        (&space, &lineage, json!({})),
    ] {
        let verb = at(target, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
        let args = json!({"lineage":lineage,"bindings":bindings,"root":true});
        commits(&mut owner, &verb, args).await;
    }
    let root = |name: &str| at(&space, Entity::Root, vec![name.into()]).unwrap();
    let runs = at(&base, Entity::Root, vec!["agentRuns".into()]).unwrap();
    let mut runs = owner.follow_handle(&runs, Read::default()).await.unwrap();
    let mut asked = owner
        .follow_handle(&root("asked"), Read::default())
        .await
        .unwrap();
    asked.next().await.unwrap();
    for (n, text) in ["first", "second", "third"].into_iter().enumerate() {
        commits(&mut owner, &root("add"), json!({"text":text})).await;
        listed(&mut runs, &["pending"].repeat(n + 1)).await;
    }

    // The runs have the owner's private label, as the notices do. An agent
    // reads them only where its delegation admits that label.
    for (signer, readers, expected) in [(7, &[1][..], true), (8, &[], false)] {
        let agent = bounded(dir, &cli.server, signer, readers).await;
        for name in ["agentNotices", "agentRuns"] {
            let view = at(&base, Entity::Root, vec![name.into()]).unwrap();
            let read = agent.read_typed(&view, Read::default()).await;
            let seen = read.is_ok_and(|delivery| {
                delivery.changes.into_values().flatten().any(|edit| {
                    let TypedEdit::Update(row) = edit else {
                        return false;
                    };
                    row.fields.iter().any(|field| {
                        matches!(&field.value, Some(TypedValue::Array(rows)) if !rows.is_empty())
                    })
                })
            });
            assert_eq!(seen, expected, "{name} {readers:?}");
        }
    }

    let all = cli.run(1, &["ls"], 0);
    assert_eq!(all["status"], "found");
    let requests = all["requests"].as_array().unwrap().clone();
    assert_eq!(requests.len(), 3, "{all}");
    assert!(
        requests
            .iter()
            .all(|r| r["queue"] == named && r["status"] == "pending"),
        "{all}"
    );
    let id = |n: usize| requests[n]["id"].as_str().unwrap();
    assert_eq!(cli.run(1, &["ls", "--queue", &named], 0), all);

    let shown = cli.run(1, &["show", id(0)], 0);
    assert_eq!(shown["request"]["id"], id(0));
    assert_eq!(shown["request"]["status"], "pending");
    assert_eq!(shown["request"]["prompt"], "Summarize\nfirst", "{shown}");

    // A writer of the queue's space sees and changes none of them.
    let theirs = cli.run(4, &["ls", "--queue", &named], 0);
    assert_eq!(theirs["requests"], json!([]));
    for command in ["show", "cancel", "remove"] {
        cli.run(4, &[command, id(0), "--queue", &named], 11);
    }

    // The person's own device uses them. An agent acting for them does not.
    let now = commonfabric_core_client::now();
    for (device, kind) in [(5, Kind::Represents), (6, Kind::ActsFor)] {
        let link = Delegation::issue(
            &key(1),
            key(device).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            now - 1000,
            Some(now + 600_000),
        )
        .unwrap();
        let file = dir.join(format!("link-{device}"));
        fs::write(&file, link.encode().unwrap()).unwrap();
        let session = ["--delegation", file.to_str().unwrap()];
        if kind == Kind::Represents {
            assert_eq!(cli.run_as(device, &session, &["ls"], 0), all);
            assert_eq!(cli.run_as(device, &session, &["show", id(0)], 0), shown);
        } else {
            for command in ["ls", "show", "cancel", "remove"] {
                let args = &[command, id(0)][..if command == "ls" { 1 } else { 2 }];
                let refused = cli.run_as(device, &session, args, 2);
                assert_eq!(refused["status"], "usage", "{refused}");
            }
        }
    }

    // Removal waits for an end.
    let early = cli.run(1, &["remove", id(0)], 24);
    assert_eq!(early["request"]["status"], "pending");
    let canceled = cli.run(1, &["cancel", id(0)], 0);
    assert_eq!(canceled["status"], "committed");
    assert_eq!(canceled["request"]["status"], "canceled");
    let again = cli.run(1, &["cancel", id(0)], 24);
    assert_eq!(again["request"]["status"], "canceled");

    // A claimed request stops too, and one with a result does not change.
    let mut worker = working(dir, &cli.server, 2).await;
    let verb = |name: &str| at(&queue, Entity::Row(instance), vec![name.into()]).unwrap();
    for n in [1, 2] {
        commits(&mut worker, &verb("claim"), json!({"requestId":id(n)})).await;
    }
    let running = cli.run(1, &["show", id(1), "--queue", &named], 0);
    assert_eq!(running["request"]["status"], "claimed");
    assert_eq!(running["request"]["claimant"], key(2).did().as_str());
    assert_eq!(
        running["request"]["claimants"][0]["claimant"],
        key(2).did().as_str()
    );
    assert_eq!(
        cli.run(1, &["cancel", id(1)], 0)["request"]["status"],
        "canceled"
    );
    let done = json!({"requestId":id(2),"result":"{\"answer\":\"done\"}"});
    commits(&mut worker, &verb("recordResult"), done).await;
    let late = cli.run(1, &["cancel", id(2)], 24);
    assert_eq!(late["request"]["status"], "completed");
    let finished = cli.run(1, &["show", id(2)], 0);
    assert_eq!(finished["request"]["result"], "{\"answer\":\"done\"}");
    listed(&mut runs, &["canceled", "canceled", "completed"]).await;

    for n in 0..3 {
        let removed = cli.run(1, &["remove", id(n)], 0);
        assert_eq!(removed["request"]["status"], "removed");
    }
    listed(&mut runs, &[]).await;
    assert_eq!(cli.run(1, &["ls"], 0)["requests"], json!([]));
    cli.run(1, &["show", id(0)], 11);

    drop((runs, asked, worker, owner));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
