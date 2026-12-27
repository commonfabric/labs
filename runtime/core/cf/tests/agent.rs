//! Runs `cf agent` against a listener with a stock request queue. Only a
//! deployment that registers a queue has requests, so the test serves one.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../server/tests/support/installed.rs"]
mod installed;
#[path = "../../server/tests/support/request_queue.rs"]
mod request_queue;

use std::{
    collections::BTreeSet, fs, os::unix::fs::PermissionsExt, path::Path, process::Command,
    sync::Arc, time::Duration,
};

use commonfabric_core_client::{
    Address, Client, Credentials, Entity, FollowHandle, Journal, Read, TypedDelivery, TypedEdit,
    TypedValue, at, parse_lenient,
};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_ir::plan::{ExecutablePlan, executable_hash};
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_server::{
    auth::Auth,
    connectors::{Harness, Registry, SinkBinding},
    directory::{
        Directory,
        system::{HOME_ROOT, Pattern},
    },
    http::serve,
};
use commonfabric_core_verify::REFUSED;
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

/// Compiles another version of the server's Home.
fn home_version(edits: &[(&str, &str)]) -> Pattern {
    let mut request = CompileRequest {
        lock_mode: LockMode::InitWithLineage(HOME_ROOT.plan.header.lineage.0),
        ..HOME_ROOT.request.clone()
    };
    for (from, to) in edits {
        let mut texts = request.modules.values_mut();
        let text = texts.find(|text| text.contains(from)).expect(from);
        *text = text.replace(from, to);
    }
    match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => Pattern::version(request, *compiled).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// A server whose space 10 asks a harness, and the home of its owner.
struct Asking {
    cli: Cli,
    stop: oneshot::Sender<()>,
    served: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
    space: Address,
    queue: Address,
    requests: Address,
}

impl Asking {
    async fn start(dir: &Path, plan: &ExecutablePlan, queue: [u8; 32]) -> Self {
        fs::create_dir_all(dir.join("public")).unwrap();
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
                Harness::new(queue, [installed::id(2)].into()),
                vec![SinkBinding {
                    plan: executable_hash(plan).unwrap(),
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
        let served = tokio::spawn(serve(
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
        let space = parse_lenient(&format!("cf://{address}/{}", key(10).did()), None).unwrap();
        Self {
            cli: Cli {
                dir: dir.into(),
                server: format!("ws://{address}"),
            },
            stop,
            served,
            queue: at(&space, Entity::Row(queue), vec![]).unwrap(),
            requests: at(&space, Entity::Row(queue), vec!["requests".into()]).unwrap(),
            space,
        }
    }

    /// Makes the root of the home and of the space that asks.
    async fn create(&self, owner: &mut Client, home: &Pattern, lineage: &str) {
        let base = owner.home_address().unwrap();
        let lock = &home.compiled.updated_lock;
        let slot = lock.principal_input("owner").unwrap();
        let bindings = json!({slot.to_string():key(1).did().as_str()});
        for (target, lineage, bindings) in [
            (&base, lock.lineage.as_str(), bindings),
            (&self.space, lineage, json!({})),
        ] {
            let verb = at(target, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
            let args = json!({"lineage":lineage,"bindings":bindings,"root":true});
            commits(owner, &verb, args).await;
        }
    }

    /// Reads the answers, which sends a request for each task.
    async fn follow(&self, owner: &mut Client) -> FollowHandle {
        let asked = at(&self.space, Entity::Root, vec!["asked".into()]).unwrap();
        let mut asked = owner.follow_handle(&asked, Read::default()).await.unwrap();
        asked.next().await.unwrap();
        asked
    }

    /// Adds a task.
    async fn ask(&self, owner: &mut Client, text: &str) {
        let add = at(&self.space, Entity::Root, vec!["add".into()]).unwrap();
        commits(owner, &add, json!({"text":text})).await;
    }

    /// Waits until the queue holds `count` requests that nobody has claimed.
    async fn waiting(&self, owner: &mut Client, count: usize) {
        let mut requests = owner
            .follow_handle(&self.requests, Read::default())
            .await
            .unwrap();
        // The queue delivers each request as a row of its own.
        let arrived = async {
            let mut rows = BTreeSet::new();
            while rows.len() < count {
                let delivery = requests.next().await.unwrap();
                for edit in delivery.changes.into_values().flatten() {
                    if let TypedEdit::Update(row) = edit {
                        rows.insert(row.id);
                    }
                }
            }
        };
        timeout(LIMIT, arrived)
            .await
            .expect("requests in the queue");
        let queue = self.queue.to_string();
        let all = self.cli.run(1, &["ls", "--queue", &queue], 0);
        let requests = all["requests"].as_array().unwrap();
        assert_eq!(requests.len(), count, "{all}");
        assert!(requests.iter().all(|r| r["status"] == "pending"), "{all}");
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.served.await.unwrap().unwrap();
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

/// Whether an array in `delivery` has a value that its reader may see.
fn has_rows(delivery: TypedDelivery) -> bool {
    delivery.changes.into_values().flatten().any(|edit| {
        let TypedEdit::Update(row) = edit else {
            return false;
        };
        row.fields
            .iter()
            .any(|field| matches!(&field.value, Some(TypedValue::Array(rows)) if !rows.is_empty()))
    })
}

/// Waits until the followed list has rows that `expected` accepts.
async fn wait_for_list(list: &mut FollowHandle, expected: impl Fn(&[Option<TypedValue>]) -> bool) {
    loop {
        let delivery = list.next().await.unwrap();
        for edit in delivery.changes.into_values().flatten() {
            if let TypedEdit::Update(row) = edit
                && let Some(TypedValue::Array(rows)) = &row.fields[0].value
                && expected(rows)
            {
                return;
            }
        }
    }
}

/// Waits until the home lists requests with exactly these statuses.
async fn listed(runs: &mut FollowHandle, expected: &[&str]) {
    // The record's fields are queue, requestId, space and status.
    const STATUSES: [&str; 4] = ["canceled", "claimed", "completed", "pending"];
    let status = |run: &Option<TypedValue>| match run {
        Some(TypedValue::Record(run)) => match &run[&3] {
            TypedValue::Enum(status) => STATUSES[*status as usize],
            status => panic!("{status:?}"),
        },
        _ => panic!("{run:?}"),
    };
    let found = wait_for_list(runs, |rows| {
        rows.iter().map(status).eq(expected.iter().copied())
    });
    timeout(LIMIT, found)
        .await
        .unwrap_or_else(|_| panic!("The home never listed {expected:?}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_commands_list_show_cancel_and_remove_requests() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (plan, lineage) = install_work(dir, SOURCE);
    let instance = install_queue(dir);
    home(dir);
    installed::create(dir, 4, &key(4), &HOME_ROOT.plan);
    let asking = Asking::start(dir, &plan, instance).await;
    let cli = &asking.cli;
    let mut owner = connect(dir, &cli.server, 1).await;
    let base = owner.home_address().unwrap();

    // Without a home there is nothing to list, but a queue can be named.
    let queue = &asking.queue;
    let named = queue.to_string();
    cli.run(1, &["ls"], 2);
    assert_eq!(
        cli.run(1, &["ls", "--queue", &named], 0)["requests"],
        json!([])
    );

    asking.create(&mut owner, &HOME_ROOT, &lineage).await;
    let runs = agent_runs(&owner);
    let mut runs = owner.follow_handle(&runs, Read::default()).await.unwrap();
    let asked = asking.follow(&mut owner).await;
    for (n, text) in ["first", "second", "third"].into_iter().enumerate() {
        asking.ask(&mut owner, text).await;
        listed(&mut runs, &["pending"].repeat(n + 1)).await;
    }

    // The runs have the owner's private label, as the notices do. An agent
    // reads them only where its delegation admits that label.
    for (signer, readers, expected) in [(7, &[1][..], true), (8, &[], false)] {
        let agent = bounded(dir, &cli.server, signer, readers).await;
        for name in ["agentNotices", "agentRuns"] {
            let view = at(&base, Entity::Root, vec![name.into()]).unwrap();
            let read = agent.read_typed(&view, Read::default()).await;
            let seen = read.is_ok_and(has_rows);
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
    let verb = |name: &str| at(queue, Entity::Row(instance), vec![name.into()]).unwrap();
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
    asking.stop().await;
}

/// Reads what the home of `key(1)` says about its agent requests.
fn agent_runs(owner: &Client) -> Address {
    let home = owner.home_address().unwrap();
    at(&home, Entity::Root, vec!["agentRuns".into()]).unwrap()
}

/// EFFECT-64. A home gets the notices in the version that it runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_of_another_version_takes_the_notices() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (plan, lineage) = install_work(dir, SOURCE);
    let queue = install_queue(dir);
    let arguments = "{ requestId: string; space: string; queue: string; status: string }";
    // The first argument moves the numbers of the others.
    let longer = arguments.replace("{ ", "{ about?: string; ");
    let version = home_version(&[(arguments, &longer)]);
    home_of(dir, &version);
    let asking = Asking::start(dir, &plan, queue).await;
    let mut owner = connect(dir, &asking.cli.server, 1).await;
    asking.create(&mut owner, &version, &lineage).await;
    let runs = agent_runs(&owner);
    let mut listing = owner.follow_handle(&runs, Read::default()).await.unwrap();
    let asked = asking.follow(&mut owner).await;
    for expected in [&["pending"][..], &["pending", "pending"]] {
        asking.ask(&mut owner, "task").await;
        listed(&mut listing, expected).await;
    }
    drop((listing, asked, owner));
    asking.stop().await;
}

/// EFFECT-64. A home without the verb gets no notice, and the request waits in
/// its queue.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_waits_where_the_home_takes_no_notices() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (plan, lineage) = install_work(dir, SOURCE);
    let queue = install_queue(dir);
    let version = home_version(&[("    announceAgent: announceAgent(state),\n", "")]);
    home_of(dir, &version);
    let asking = Asking::start(dir, &plan, queue).await;
    let mut owner = connect(dir, &asking.cli.server, 1).await;
    asking.create(&mut owner, &version, &lineage).await;
    let asked = asking.follow(&mut owner).await;
    for count in 1..=2 {
        asking.ask(&mut owner, "task").await;
        asking.waiting(&mut owner, count).await;
    }
    assert_eq!(asking.cli.run(1, &["ls"], 0)["requests"], json!([]));
    drop((asked, owner));
    asking.stop().await;
}

/// EFFECT-64. A server that cannot run the installed home keeps the notice, and
/// the home gets it once a server can.
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_waits_while_the_server_refuses_the_home() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (plan, lineage) = install_work(dir, SOURCE);
    let queue = install_queue(dir);
    // Only this test uses the version, so it can have it refused.
    let version = home_version(&[("Agent runs", "Runs of agents")]);
    home_of(dir, &version);
    let asking = Asking::start(dir, &plan, queue).await;
    let mut owner = connect(dir, &asking.cli.server, 1).await;
    asking.create(&mut owner, &version, &lineage).await;
    drop(owner);
    asking.stop().await;

    REFUSED.lock().unwrap().insert(version.hash());
    let asking = Asking::start(dir, &plan, queue).await;
    let mut owner = connect(dir, &asking.cli.server, 1).await;
    let asked = asking.follow(&mut owner).await;
    asking.ask(&mut owner, "first").await;
    asking.waiting(&mut owner, 1).await;
    drop((asked, owner));
    asking.stop().await;

    REFUSED.lock().unwrap().remove(&version.hash());
    let asking = Asking::start(dir, &plan, queue).await;
    let mut owner = connect(dir, &asking.cli.server, 1).await;
    let runs = agent_runs(&owner);
    let mut listing = owner.follow_handle(&runs, Read::default()).await.unwrap();
    let asked = asking.follow(&mut owner).await;
    asking.ask(&mut owner, "second").await;
    listed(&mut listing, &["pending", "pending"]).await;
    drop((listing, asked, owner));
    asking.stop().await;
}
