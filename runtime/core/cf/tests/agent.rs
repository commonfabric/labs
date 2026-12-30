//! The server index and a space's own request verbs through `cf agent`.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../server/tests/support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "../../server/tests/support/request_queue.rs"]
mod request_queue;

use std::{
    collections::BTreeSet, fs, os::unix::fs::PermissionsExt, path::Path, process::Command,
    sync::Arc, time::Duration,
};

use commonfabric_core_client::{
    Address, Client, Credentials, Entity, FollowHandle, Journal, Read, TypedEdit, at, parse_lenient,
};

use commonfabric_core_identity::{Delegation, Kind, Scope};

use commonfabric_core_server::{
    auth::Auth,
    connectors::Registry,
    directory::{
        Directory,
        system::{HOME_ROOT, Pattern},
    },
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
    async fn start(dir: &Path) -> Self {
        fs::create_dir_all(dir.join("public")).unwrap();
        let registry = Registry::default();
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
            queue: at(&space, Entity::SpaceInstance, vec![]).unwrap(),
            requests: at(&space, Entity::SpaceInstance, vec!["requests".into()]).unwrap(),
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

#[tokio::test(flavor = "multi_thread")]
async fn agent_commands_list_show_cancel_and_remove_requests() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (_, lineage) = install_work(dir, SOURCE);
    installed::writer(dir, 10, 4);
    let (_, second_lineage) = install_pattern(dir, 11, "Work", SOURCE);
    home(dir);
    installed::create(dir, 4, &key(4), &HOME_ROOT.plan);
    let asking = Asking::start(dir).await;
    let cli = &asking.cli;
    let mut owner = connect(dir, &cli.server, 1).await;
    let base = owner.home_address().unwrap();

    // Listing does not require a Home pattern.
    let queue = &asking.queue;
    let named = queue.to_string();
    assert_eq!(cli.run(1, &["ls"], 0)["requests"], json!([]));
    assert_eq!(
        cli.run(1, &["ls", "--queue", &named], 0)["requests"],
        json!([])
    );

    asking.create(&mut owner, &HOME_ROOT, &lineage).await;
    let list = at(&base, Entity::SpaceInstance, vec!["requests".into()]).unwrap();
    let mut runs = owner
        .follow_handle(&list, Read::all_requests())
        .await
        .unwrap();
    runs.next().await.unwrap();
    let asked = asking.follow(&mut owner).await;
    for (n, text) in ["first", "second", "third"].into_iter().enumerate() {
        asking.ask(&mut owner, text).await;
        asking.waiting(&mut owner, n + 1).await;
        timeout(LIMIT, runs.next()).await.unwrap().unwrap();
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
    let local = cli.run(1, &["ls", "--queue", &named], 0);
    assert_eq!(local["requests"].as_array().unwrap().len(), 3);

    let shown = cli.run(1, &["show", id(0)], 0);
    assert_eq!(shown["request"]["id"], id(0));
    assert_eq!(shown["request"]["status"], "pending");
    assert!(
        shown["request"]["prompt"]
            .as_str()
            .unwrap()
            .starts_with("Summarize\n"),
        "{shown}"
    );

    // A writer of the queue's space sees and changes none of them.
    let theirs = cli.run(4, &["ls", "--queue", &named], 0);
    assert_eq!(theirs["requests"], json!([]));
    for command in ["show", "cancel", "remove"] {
        cli.run(4, &[command, id(0), "--queue", &named], 11);
    }

    // A session that acts for the person gets the verbs in its delegation.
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
        assert_eq!(cli.run_as(device, &session, &["ls"], 0), all);
        assert_eq!(cli.run_as(device, &session, &["show", id(0)], 0), shown);
    }
    let link = Delegation::issue(
        &key(1),
        key(7).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope {
            verbs: commonfabric_core_identity::Covered::Only(vec![]),
            ..Scope::ALL
        },
        now - 1000,
        Some(now + 600_000),
    )
    .unwrap();
    let file = dir.join("read-only");
    fs::write(&file, link.encode().unwrap()).unwrap();
    let reader = ["--delegation", file.to_str().unwrap()];
    let refused = cli.run_as(7, &reader, &["cancel", id(0)], 4);
    assert_eq!(refused["class"], "not-found", "{refused}");
    let file = dir.join("link-6");
    let session = ["--delegation", file.to_str().unwrap()];

    // Removal waits for an end.
    let early = cli.run(1, &["remove", id(0)], 26);
    assert_eq!(early["request"]["status"], "pending");
    let canceled = cli.run_as(6, &session, &["cancel", id(0)], 0);
    assert_eq!(canceled["status"], "committed");
    assert_eq!(canceled["request"]["status"], "canceled");
    let again = cli.run(1, &["cancel", id(0)], 26);
    assert_eq!(again["request"]["status"], "canceled");

    // A claimed request stops too, and one with a result does not change.
    let mut worker = working(dir, &cli.server, 2).await;
    let verb = |name: &str| at(queue, Entity::SpaceInstance, vec![name.into()]).unwrap();
    for n in [1, 2] {
        commits(
            &mut worker,
            &verb("claim-request"),
            json!({"requestId":id(n)}),
        )
        .await;
    }
    let running = cli.run(1, &["show", id(1), "--queue", &named], 0);
    assert_eq!(running["request"]["status"], "claimed");
    assert_eq!(running["request"]["claimant"], key(2).did().as_str());
    assert_eq!(running["request"]["claims"], 1);
    assert_eq!(
        cli.run(1, &["cancel", id(1)], 0)["request"]["status"],
        "canceled"
    );
    let done = json!({"requestId":id(2),"result":"{\"answer\":\"done\"}"});
    commits(&mut worker, &verb("settle-request"), done).await;
    let late = cli.run(1, &["cancel", id(2)], 26);
    assert_eq!(late["request"]["status"], "completed");
    let finished = cli.run(1, &["show", id(2)], 0);
    assert_eq!(finished["request"]["result"], "{\"answer\":\"done\"}");

    for n in 0..3 {
        let removed = cli.run_as(6, &session, &["remove", id(n)], 0);
        assert_eq!(removed["request"]["status"], "removed");
    }

    assert_eq!(cli.run(1, &["ls"], 0)["requests"], json!([]));
    cli.run(1, &["show", id(0)], 11);

    // The list spans spaces. Naming one of them still confines the read.
    let second = Address::new(
        base.authority().clone(),
        Some(key(11).did().to_string()),
        None,
        vec![],
    )
    .unwrap();
    let instantiate = at(&second, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
    commits(
        &mut owner,
        &instantiate,
        json!({"lineage":second_lineage,"bindings":{},"root":true}),
    )
    .await;
    let view = at(&second, Entity::Root, vec!["asked".into()]).unwrap();
    let mut following = owner.follow_handle(&view, Read::default()).await.unwrap();
    following.next().await.unwrap();
    let add = at(&second, Entity::Root, vec!["add".into()]).unwrap();
    let list = at(&second, Entity::SpaceInstance, vec!["requests".into()]).unwrap();
    let mut ready = owner.follow_handle(&list, Read::default()).await.unwrap();
    ready.next().await.unwrap();
    commits(&mut owner, &add, json!({"text":"another space"})).await;
    timeout(LIMIT, ready.next()).await.unwrap().unwrap();
    asking.ask(&mut owner, "once more").await;
    asking.waiting(&mut owner, 1).await;
    let list = cli.run_as(6, &session, &["ls"], 0);
    let spaces = list["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["queue"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(spaces.len(), 2, "{list}");
    assert!(spaces.contains(named.as_str()));
    drop((runs, asked, worker, owner, ready, following));
    asking.stop().await;
}
