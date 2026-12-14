//! Drives both unmodified executables through the signed directory listener.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use commonfabric_core_client::{now, parse_lenient};
use commonfabric_core_identity::SigningKey;
use serde_json::{Value, json};
use tempfile::TempDir;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    _process: Process,
    dir: TempDir,
    origin: String,
}

fn did(n: u8) -> String {
    SigningKey::from_seed(&[n; 32]).did().to_string()
}

fn binary() -> PathBuf {
    let dir = Path::new(env!("CARGO_BIN_EXE_cf-row")).parent().unwrap();
    let mut build = Command::new(env!("CARGO"));
    build.args([
        "build",
        "--locked",
        "-p",
        "commonfabric-core-server",
        "--bin",
        "commonfabric-row-server",
    ]);
    if dir.ends_with("release") {
        build.arg("--release");
    }
    assert!(build.status().unwrap().success());
    dir.join("commonfabric-row-server")
}

impl Server {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("public")).unwrap();
        fs::write(root.join("seed"), [9; 32]).unwrap();
        let creation = json!({
            "creators": { did(1): 4 },
            "sender_role": true, "invitation_lifetime_ms": 120000, "invitation_by_secret": true
        });
        fs::write(root.join("creation.json"), creation.to_string()).unwrap();
        let config = json!({
            "listen": "127.0.0.1:0", "static_dir": root.join("public"),
            "data_dir": root, "server": did(9)
        });
        fs::write(root.join("config.json"), config.to_string()).unwrap();
        let mut process = Process(
            Command::new(binary())
                .args(["--compile-mode", "in-process"])
                .arg(root.join("config.json"))
                .env_remove("CF_ROW_AUTHORITY")
                .env("CF_ROW_SIGNING_SEED_FILE", root.join("seed"))
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut stderr = BufReader::new(process.0.stderr.take().unwrap());
        let mut line = String::new();
        stderr.read_line(&mut line).unwrap();
        let addr = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("{line}"));
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::stderr());
        });
        Self {
            _process: process,
            dir,
            origin: format!("ws://{addr}"),
        }
    }

    fn command(&self, n: u8, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cf-row"));
        cmd.current_dir(self.dir.path())
            .env_remove("CF_ROW_KEY_FILE")
            .env("CF_ROW_SEED", hex::encode([n; 32]))
            .env("CF_ROW_SERVER", &self.origin)
            .env("CF_ROW_DEPLOYMENT", did(9))
            .env("CF_ROW_JOURNAL", self.dir.path().join("journal"))
            .args(args);
        cmd
    }

    fn run(&self, n: u8, args: &[&str], code: i32) -> Value {
        let mut child = self
            .command(n, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if args.contains(&"--confirm-stdin") {
            child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
        }
        let result = child.wait_with_output().unwrap();
        let stdout = String::from_utf8(result.stdout).unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(
            result.status.code(),
            Some(code),
            "{args:?}\n{stdout}\n{stderr}"
        );
        if args.contains(&"--confirm-stdin") {
            assert!(
                stderr.contains("Review the following action") && stderr.contains("arguments"),
                "{stderr}"
            )
        }
        serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("{args:?} {stdout} {stderr}"))
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.run(1, args, 0)
    }
}

const MAIN: &str = r#"import {pattern,handler,type PatternState,type Default} from './api';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));
"#;

fn scalar(reply: &Value) -> &Value {
    let edit = reply["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["op"] == "update")
        .unwrap();
    assert!(reply["rows"].as_array().unwrap().contains(&edit["address"]));
    let fields = edit["fields"].as_object().unwrap();
    assert_eq!(fields.len(), 1);
    fields.values().next().unwrap()
}

#[test]
fn signed_directory_lifecycle() {
    let s = Server::start();
    let dir = s.dir.path();
    s.run(1, &["--deployment", &did(8), "create"], 1);
    s.run(3, &["create"], 3);
    let generated = s.ok(&["keygen", "signer"]);
    assert_eq!(s.ok(&["identity", "--key", "signer"]), generated);
    s.run(1, &["keygen", "signer"], 1);
    let created = s.ok(&["create"]);
    assert_eq!(
        s.ok(&["replay", created["client_event_id"].as_str().unwrap()])["address"],
        created["address"]
    );
    let space = created["address"].as_str().unwrap();
    let reserved = created["space_instance"].as_str().unwrap();
    let typed = format!("{}/~space/", space.replacen("cf", "CF", 1));
    assert_eq!(s.ok(&["resolve", &typed])["address"], reserved);
    assert_eq!(parse_lenient(reserved, None).unwrap().to_string(), reserved);
    s.run(2, &["resolve", space], 11);
    fs::write(dir.join("main.tsx"), MAIN).unwrap();
    fs::write(dir.join("api.ts"), "export * from './language.ts';\r\n").unwrap();
    fs::write(
        dir.join("language.ts"),
        "export * from '@commonfabric/pattern-language';",
    )
    .unwrap();
    fs::write(dir.join("unused.ts"), "invalid!").unwrap();
    let saved = s.ok(&["save", space, "main.tsx", "--first"]);
    assert_eq!(saved["revision"], 1);
    let hash = saved["plan_hash"].as_str().unwrap();
    let lineage = saved["lineage"].as_str().unwrap();
    let source = s.ok(&["source", space, hash]);
    assert_eq!(source["lock"], saved["lock"]);
    assert_eq!(source["modules"].as_object().unwrap().len(), 3);
    for file in ["main.tsx", "api.ts", "language.ts"] {
        assert_eq!(
            source["modules"][file],
            fs::read_to_string(dir.join(file)).unwrap()
        );
    }
    assert_eq!(
        s.ok(&["replay", saved["client_event_id"].as_str().unwrap()])["revision"],
        1
    );
    fs::write(dir.join("lock"), saved["lock"].as_str().unwrap()).unwrap();
    let checked = s.ok(&[
        "check",
        space,
        "main.tsx",
        "--lock",
        "lock",
        "--revision",
        "1",
    ]);
    assert_eq!(checked["status"], "checked");
    assert!(checked["changes"].is_array());
    fs::write(
        dir.join("bad.tsx"),
        MAIN.replace("s.items.length", "s.missing"),
    )
    .unwrap();
    let bad = s.run(1, &["check", space, "bad.tsx", "--first"], 4);
    assert_eq!(bad["check"], true);
    assert!(
        !bad["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        s.run(
            1,
            &["save", space, "main.tsx", "--lock", "lock", "--first"],
            26
        )["revision"],
        1
    );
    let instance = s.ok(&["instantiate", space, lineage]);
    let app = instance["instance"].as_str().unwrap();
    let installed = instance["client_event_id"].as_str().unwrap();
    assert_eq!(s.ok(&["outcome", installed])["instance"], app);
    assert_eq!(s.ok(&["replay", installed])["instance"], app);
    let description = s.ok(&["describe", app]);
    assert_eq!(description["plan_hash"], hash);
    let add = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "add")
        .unwrap();
    let field = add["event"]["record"][0]["name"].as_str().unwrap();
    let args = json!({field:"added"}).to_string();
    let view = format!("{app}/count");
    let first = s.ok(&["read", &view]);
    let verb = format!("{app}/add");
    let mut follow = Process(
        s.command(1, &["follow", &view])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let stdout = follow.0.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx
                .send(serde_json::from_str::<Value>(&line.unwrap()).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    let next = || rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    let baseline = next();
    assert_eq!(baseline["status"], "first");
    assert_eq!(scalar(&first), &json!(0.0));
    assert_eq!(scalar(&baseline), scalar(&first));
    let reply = s.ok(&["call", &verb, &args]);
    let delta = next();
    assert_eq!(delta["status"], "delta");
    assert_eq!(scalar(&delta), &json!(1.0));
    assert!(!delta["projection"].as_str().unwrap().is_empty());
    drop(follow);
    let id = reply["client_event_id"].as_str().unwrap();
    let path = dir.join("journal").join(format!("{id}.json"));
    let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(record["target"], verb);
    assert_eq!(record["verb"], "add");
    assert_eq!(record["args"][field], "added");
    s.run(
        1,
        &[
            "outcome",
            &"00".repeat(32),
            "--space",
            space,
            "--target",
            reply["outcome_target"].as_str().unwrap(),
        ],
        8,
    );
    assert!(record["timestamp"].is_u64());
    assert!(record["request"].is_string());
    fs::remove_file(path.with_extension("receipt")).unwrap();
    assert_eq!(
        s.ok(&["journal", "--pending"])["entries"][0]["client_event_id"],
        id
    );
    s.run(2, &["outcome", id], 2);
    assert_eq!(s.ok(&["outcome", id])["position"], reply["position"]);
    assert_eq!(s.ok(&["replay", id])["position"], reply["position"]);
    assert_ne!(first["projection"], s.ok(&["read", &view])["projection"]);
    assert_eq!(s.ok(&["source", space, hash]), source);
    s.ok(&["undo", space, id]);
    assert_eq!(first["projection"], s.ok(&["read", &view])["projection"]);
    let entries = s.ok(&["journal"]);
    assert!(
        entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["client_event_id"] == id && e["outcome"]["status"] == "committed")
    );
    s.run(1, &["grant", space, &did(2), "reader"], 27);
    s.run(2, &["resolve", space], 11);
    s.ok(&["grant", space, &did(2), "reader", "--confirm-stdin"]);
    s.run(2, &["read", &view], 0);
    s.run(2, &["source", space, hash], 3);
    s.run(2, &["call", &verb, &args], 4);
    s.ok(&["revoke", space, &did(2), "--confirm-stdin"]);
    s.run(2, &["resolve", space], 11);
    let invite = s.ok(&[
        "invite",
        space,
        "reader",
        "--expires",
        &(now() + 60000).to_string(),
        "--addressee",
        &did(2),
        "--confirm-stdin",
    ]);
    let gift = invite["invitation"].as_str().unwrap();
    s.run(2, &["preview", reserved, gift], 0);
    s.run(2, &["redeem", reserved, gift], 0);
    s.run(2, &["leave", space], 0);
    s.ok(&["withdraw", space, gift]);
    s.ok(&["name", space, "example", app]);
    s.ok(&["unname", space, "example"]);
    s.ok(&["members", space]);
    s.ok(&["lineages", space]);
    s.ok(&["instances", space]);
    s.ok(&["history", space]);
    s.ok(&["names", space]);
    s.run(1, &["members", space, "--scope", r#"{"reads":[]}"#], 11);
    let home = s.ok(&["create", "--home"]);
    let home = home["address"].as_str().unwrap();
    s.run(
        1,
        &[
            "delegation",
            "issue",
            home,
            &did(2),
            "--expires",
            &(now() + 60000).to_string(),
            "--out",
            "link",
        ],
        0,
    );
    s.run(2, &["members", space, "--delegation", "link"], 0);
    s.run(
        2,
        &[
            "members",
            space,
            "--delegation",
            "link",
            "--scope",
            r#"{"role":"reader"}"#,
        ],
        11,
    );
    let revoked = || {
        let listed = s.ok(&["delegation", "list", home]);
        assert_eq!(listed["rows"].as_array().unwrap().len(), 1);
        listed["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == "update")
            .unwrap()["fields"]["4"]
            .as_bool()
            .unwrap()
    };
    assert!(!revoked());
    s.ok(&["delegation", "revoke", home, &did(2)]);
    assert!(revoked());
    let branch = s.ok(&["branch", space, &instance["position"].to_string()]);
    let number = branch["branch"].to_string();
    s.ok(&["branches", space]);
    s.ok(&[
        "check",
        space,
        "main.tsx",
        "--branch",
        &number,
        "--revision",
        "1",
        "--lock",
        "lock",
    ]);
    s.ok(&[
        "save",
        space,
        "main.tsx",
        "--branch",
        &number,
        "--revision",
        "1",
        "--lock",
        "lock",
    ]);
    s.ok(&["discard", space, &number]);
    let second = s.ok(&["branch", space, &instance["position"].to_string()]);
    s.ok(&["merge", space, &second["branch"].to_string()]);
    s.ok(&[
        "recover",
        space,
        &instance["position"].to_string(),
        "--confirm-stdin",
    ]);
    fs::write(
        dir.join("main.tsx"),
        format!("{MAIN}\n// Additional documentation.\n"),
    )
    .unwrap();
    let edited = s.ok(&[
        "save",
        space,
        "main.tsx",
        "--revision",
        "1",
        "--lock",
        "lock",
    ]);
    assert_eq!(edited["revision"], 2);
    assert_eq!(edited["plan_hash"], hash);
    s.ok(&["remove", space, app]);
    s.ok(&["forget", space, lineage]);
    fs::write(
        dir.join("bound.ts"),
        r#"import {pattern,type PatternState} from './api';
export const Bound = pattern((s:PatternState<{title:string}>)=>({heading:s.title}));
"#,
    )
    .unwrap();
    let bound = s.ok(&["save", space, "bound.ts", "--first"]);
    let lock: Value = serde_json::from_str(bound["lock"].as_str().unwrap()).unwrap();
    let input = lock["exports"]["active"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(key, _)| key.starts_with("input:") && key.ends_with(".title"))
        .unwrap()
        .1
        .to_string();
    let bindings = json!({input.clone():"before"}).to_string();
    let bound = s.ok(&[
        "instantiate",
        space,
        bound["lineage"].as_str().unwrap(),
        "--bindings",
        &bindings,
    ]);
    let app = bound["instance"].as_str().unwrap();
    let heading = format!("{app}/heading");
    let before = s.ok(&["read", &heading]);
    s.ok(&["bind", space, app, &input, r#""after""#]);
    let after = s.ok(&["read", &heading]);
    assert_eq!(scalar(&before), "before");
    assert_eq!(scalar(&after), "after");
    assert_ne!(before["projection"], after["projection"]);
    s.ok(&["delete", space, "--confirm-stdin"]);
}

#[test]
fn piped_follow_discloses_the_terms_before_a_remote_refusal_without_prompting() {
    let server = Server::start();
    let created = server.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let lineage = hex::encode([3; 32]);
    let publisher = did(2);
    // A nonmember cannot resolve the target. The disclosure precedes
    // resolution and must not consume even one line of piped input.
    for options in [
        vec![
            lineage.as_str(),
            "--source",
            space,
            "--publisher",
            publisher.as_str(),
        ],
        vec!["--standing"],
    ] {
        let mut child = server
            .command(2, &["follow", space])
            .args(&options)
            .args(["--mode", "auto", "--hold-ms", "300"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"no\n").unwrap();
        let result = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(11), "{stderr}");
        assert!(!stderr.contains("Type yes"));
        for term in [
            "auto",
            "300 ms",
            "whole",
            "no owner present",
            "owner leaves",
            "source server",
            "principal",
        ] {
            assert!(stderr.contains(term), "{stderr}");
        }
        if options.len() == 1 {
            assert!(stderr.contains("Every pattern"));
        } else {
            for term in [&lineage, &publisher, space] {
                assert!(stderr.contains(term));
            }
        }
    }
}
