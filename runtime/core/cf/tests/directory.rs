//! Drives both unmodified executables through the signed directory listener.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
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
    deployment: String,
    /// The lines that the server logs, ending when it does.
    log: std::sync::mpsc::Receiver<String>,
}

fn did(n: u8) -> String {
    SigningKey::from_seed(&[n; 32]).did().to_string()
}

fn binary() -> &'static Path {
    static SERVER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    SERVER.get_or_init(build_server)
}

fn build_server() -> PathBuf {
    if let Some(bin) = std::env::var_os("CF_TEST_BIN_DIR") {
        return PathBuf::from(bin).join("commonfabric-row-server");
    }
    let dir = Path::new(env!("CARGO_BIN_EXE_cf")).parent().unwrap();
    let mut build = Command::new(env!("CARGO"));
    build.args([
        "build",
        "--locked",
        "--workspace",
        "--bin",
        "commonfabric-row-server",
        "--bin",
        "commonfabric-compiler",
    ]);
    if dir.ends_with("release") {
        build.arg("--release");
    }
    assert!(build.status().unwrap().success());
    dir.join("commonfabric-row-server")
}

impl Server {
    fn start() -> Self {
        Self::configured(9, json!({}))
    }

    fn configured(deployment: u8, policy: Value) -> Self {
        Self::with_mode(deployment, policy, "in-process")
    }

    fn configured_peer(deployment: u8, peer: u8, secret: &str) -> (Self, std::net::SocketAddr) {
        for _ in 0..8 {
            let address = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap();
            let policy = json!({"peers":[{"listen":address,"server":did(peer),"secret":secret}]});
            match Self::try_with_mode(deployment, policy, "in-process") {
                Ok(server) => return (server, address),
                Err(message) if message.contains("Address already in use") => continue,
                Err(message) => panic!("Server startup failed: {message}"),
            }
        }
        panic!("Unable to bind peer listener after retries");
    }

    fn with_mode(deployment: u8, policy: Value, mode: &str) -> Self {
        Self::try_with_mode(deployment, policy, mode).unwrap_or_else(|message| panic!("{message}"))
    }

    /// A server that computes each read a second time from every relation
    /// and ends on a difference.
    fn checking_loads() -> Self {
        let dir = Self::deployed(9, json!({}));
        Self::try_launch_with(dir, 9, "in-process", Some(true))
            .unwrap_or_else(|message| panic!("{message}"))
    }

    /// A server whose reads load only what their views read, whatever the
    /// test process was started with, for a test that counts those loads.
    fn counting_loads() -> Self {
        let dir = Self::deployed(9, json!({}));
        Self::try_launch_with(dir, 9, "in-process", Some(false))
            .unwrap_or_else(|message| panic!("{message}"))
    }

    fn try_with_mode(deployment: u8, policy: Value, mode: &str) -> Result<Self, String> {
        Self::try_launch_mode(Self::deployed(deployment, policy), deployment, mode)
    }

    fn deployed(deployment: u8, policy: Value) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("public")).unwrap();
        fs::write(root.join("seed"), [deployment; 32]).unwrap();
        fs::create_dir(root.join("spaces")).unwrap();
        fs::write(root.join("spaces/follow.json"), policy.to_string()).unwrap();
        let creation = json!({
            "creators": { did(1): 5 },
            "invitation_lifetime_ms": 120000
        });
        fs::write(root.join("creation.json"), creation.to_string()).unwrap();
        let config = json!({
            "listen": "127.0.0.1:0", "static_dir": root.join("public"),
            "data_dir": root, "server": did(deployment)
        });
        fs::write(root.join("config.json"), config.to_string()).unwrap();
        dir
    }
    fn launch(dir: TempDir, deployment: u8) -> Self {
        Self::launch_mode(dir, deployment, "in-process")
    }

    /// What `/health` returns.
    fn health(&self) -> Value {
        use std::io::{Read, Write};
        let host = self.origin.strip_prefix("ws://").unwrap();
        let mut stream = std::net::TcpStream::connect(host).unwrap();
        let request = format!("GET /health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        serde_json::from_str(body).unwrap()
    }

    fn launch_mode(dir: TempDir, deployment: u8, mode: &str) -> Self {
        Self::try_launch_mode(dir, deployment, mode).unwrap_or_else(|message| panic!("{message}"))
    }

    fn try_launch_mode(dir: TempDir, deployment: u8, mode: &str) -> Result<Self, String> {
        Self::try_launch_with(dir, deployment, mode, None)
    }

    /// `check_loads` sets or removes `CF_CHECK_LOADS` for the server, and
    /// `None` leaves it as the test process has it. A server without the check
    /// has one worker, so that it evaluates every view once, in the turn of its
    /// space. With more workers, a view that takes longer than 25 ms starts
    /// again on a copy, and the work log counts both evaluations.
    fn try_launch_with(
        dir: TempDir,
        deployment: u8,
        mode: &str,
        check_loads: Option<bool>,
    ) -> Result<Self, String> {
        let root = dir.path();
        let mut command = Command::new(binary());
        match check_loads {
            Some(true) => command.env("CF_CHECK_LOADS", "1"),
            Some(false) => command
                .env_remove("CF_CHECK_LOADS")
                .env("CF_DIRECTORY_WORKERS", "1"),
            None => &mut command,
        };
        let process = Process(
            command
                .args(["--compile-mode", mode])
                .arg(root.join("config.json"))
                .env_remove("CF_AUTHORITY")
                .env("TOKIO_WORKER_THREADS", "2")
                .env("CF_SIGNING_SEED_FILE", root.join("seed"))
                .env("CF_WORK_LOG", root.join("work.jsonl"))
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        Self::try_listening(process, dir, did(deployment))
    }

    fn listening(process: Process, dir: TempDir, deployment: String) -> Self {
        Self::try_listening(process, dir, deployment).unwrap_or_else(|message| panic!("{message}"))
    }

    fn try_listening(
        mut process: Process,
        dir: TempDir,
        deployment: String,
    ) -> Result<Self, String> {
        let mut stderr = BufReader::new(process.0.stderr.take().unwrap());
        let mut line = String::new();
        stderr.read_line(&mut line).unwrap();
        // Before the server listens, it logs each space that it cannot open,
        // and each of its own patterns that it cannot update or read.
        while line.starts_with("Damaged space ")
            || line.starts_with("Proposals release ")
            || line.contains(" was not updated and keeps its installed version: ")
            || line.starts_with("Space ") && line.contains(" fenced: ")
        {
            eprint!("{line}");
            line.clear();
            stderr.read_line(&mut line).unwrap();
        }
        let Some(addr) = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
        else {
            return Err(format!("Server startup {:?}: {line}", process.0.try_wait()));
        };
        let (lines, log) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                eprintln!("{line}");
                let _ = lines.send(line);
            }
        });
        Ok(Self {
            log,
            _process: process,
            deployment,
            dir,
            origin: format!("ws://{addr}"),
        })
    }

    fn database(&self, address: &str) -> PathBuf {
        let did = address
            .rsplit('/')
            .next()
            .unwrap()
            .parse::<commonfabric_core_identity::MlDsa65Did>()
            .unwrap();
        let hash = hex::encode(did.digest());
        self.dir
            .path()
            .join("spaces/data")
            .join(&hash[..2])
            .join(&hash[2..4])
            .join(hash)
            .join("space.sqlite")
    }

    fn command(&self, n: u8, args: &[&str]) -> Command {
        let cli = env!("CARGO_BIN_EXE_cf");
        let mut cmd = if args.contains(&"--confirm-stdin") {
            let mut terminal = Command::new("python3");
            terminal
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../tests/terminal_input.py"
                ))
                .arg(cli);
            terminal
        } else {
            Command::new(cli)
        };
        cmd.current_dir(self.dir.path())
            .env_remove("CF_KEY_FILE")
            .env("CF_SEED", hex::encode([n; 32]))
            .env("CF_SERVER", &self.origin)
            .env("CF_DEPLOYMENT", &self.deployment)
            .env("CF_JOURNAL", self.dir.path().join("journal"))
            .args(args);
        cmd
    }

    fn run(&self, n: u8, args: &[&str], code: i32) -> Value {
        self.run_with_stderr(n, args, code).0
    }

    fn run_with_stderr(&self, n: u8, args: &[&str], code: i32) -> (Value, String) {
        self.run_with_confirmations(n, args, code, 1)
    }

    fn run_with_confirmations(
        &self,
        n: u8,
        args: &[&str],
        code: i32,
        confirmations: usize,
    ) -> (Value, String) {
        let mut child = self
            .command(n, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if args.contains(&"--confirm-stdin") {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(&b"yes\n".repeat(confirmations))
                .unwrap();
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
        let reply =
            serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("{args:?} {stdout} {stderr}"));
        (reply, stderr)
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
fn home_root_in_process() {
    install_home("in-process");
}

#[test]
fn home_root_isolated() {
    install_home("isolated");
}

fn write_home_update(directory: &Path) {
    use commonfabric_core_server::directory::system::HOME_ROOT;

    for (file, source) in &HOME_ROOT.request.modules {
        let path = directory.join(file);
        if file == "cards.tsx" {
            fs::write(path, source.replace("14px", "15px")).unwrap();
        } else {
            fs::write(path, source).unwrap();
        }
    }
}

fn install_home(mode: &str) {
    let s = Server::with_mode(9, json!({}), mode);
    let patterns = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns");
    let entry = patterns.join("system/home/main.tsx");
    let compiler = binary().with_file_name("commonfabric-compiler");
    assert!(
        Command::new(compiler)
            .current_dir(s.dir.path())
            .arg("--compile")
            .arg(&entry)
            .args(["--out-dir", "out"])
            .status()
            .unwrap()
            .success()
    );
    let lock: Value =
        serde_json::from_slice(&fs::read(s.dir.path().join("out/root.lock")).unwrap()).unwrap();
    let lineage = lock["lineage"].as_str().unwrap();
    let created = s.ok(&["create", "--home", "--root", lineage]);
    let home = created["address"].as_str().unwrap();
    for file in [
        "apps/topics/ui.tsx",
        "apps/shared-note/main.tsx",
        "system/home-protocols/main.tsx",
        "system/fabrichat/main.tsx",
        "system/home/main.tsx",
    ] {
        let path = patterns.join(file);
        let path = path.to_str().unwrap();
        let source = patterns.join("system");
        let root = if file == "system/fabrichat/main.tsx" {
            source.as_path()
        } else {
            Path::new(path).parent().unwrap()
        };
        let root = root.to_str().unwrap();
        assert_eq!(
            s.ok(&["check", home, path, "--root", root, "--first"])["status"],
            "checked"
        );
        if file == "system/fabrichat/main.tsx" {
            assert_eq!(
                s.ok(&["save", home, path, "--root", root, "--first"])["status"],
                "committed"
            );
        }
    }
    let entry = entry.to_str().unwrap();
    let saved = s.ok(&["save", home, entry, "--first"]);
    let position = newest_position(&s, home);
    assert_eq!(saved["lineage"], lineage);
    assert_eq!(
        saved["lock"],
        fs::read_to_string(s.dir.path().join("out/root.lock")).unwrap()
    );
    assert_eq!(
        s.ok(&[
            "check",
            home,
            entry,
            "--revision",
            "1",
            "--lock",
            "out/root.lock"
        ])["status"],
        "checked"
    );
    let conflict = s.run(
        1,
        &["save", home, entry, "--first", "--lock", "out/root.lock"],
        26,
    );
    assert_eq!(conflict["class"], "guard");
    assert_eq!(conflict["revision"], 1);
    let instance = s.ok(&["instantiate", home, lineage, "--root"]);
    assert_eq!(instance["status"], "committed");
    let root = s.ok(&["resolve", &format!("{home}/~root")]);
    assert_eq!(root["status"], "found");
    assert_eq!(root["target"]["kind"], "instance");
    assert_eq!(root["target"]["lineage"], lineage);
    assert_eq!(root["target"]["plan_hash"], saved["plan_hash"]);
    invalid_source(&s, home);

    // Replaying an upgrade needs the old NoteCard and its replacement.
    if mode == "in-process" {
        write_home_update(s.dir.path());
        let branch = s.ok(&["branch", home, &position]);
        let id = branch["branch"].to_string();
        let next = s.ok(&[
            "save",
            home,
            "main.tsx",
            "--branch",
            &id,
            "--revision",
            "1",
            "--lock",
            "out/root.lock",
        ]);
        assert_ne!(next["sub_plans"], saved["sub_plans"]);
        s.ok(&["merge", home, &id]);
        assert_eq!(
            s.ok(&["resolve", &format!("{home}/~root")])["target"]["plan_hash"],
            next["plan_hash"]
        );
    }
}

fn invalid_source(s: &Server, space: &str) {
    fs::write(
        s.dir.path().join("bad.tsx"),
        MAIN.replace("./api", "@commonfabric/pattern-language")
            .replace("s.items.length", "s.missing"),
    )
    .unwrap();
    for command in ["save", "check"] {
        let result = s.run(1, &[command, space, "bad.tsx", "--first"], 4);
        assert_eq!(result["class"], "invalid", "{result}");
        let error = &result["diagnostics"][0];
        assert_eq!(error["file"], "bad.tsx");
        assert_eq!(error["line"], 4);
        assert_eq!(error["code"], "Type error");
        assert_eq!(error["message"], "unknown field missing");
        let denied = s.run(2, &[command, space, "bad.tsx", "--first"], 21);
        assert_eq!(denied["class"], "not-found");
        assert_eq!(denied["diagnostics"], json!([]));
    }
}

#[test]
fn a_mixed_flow_reaches_the_owner_as_a_notice_on_check_and_save() {
    let s = Server::with_mode(9, json!({}), "isolated");
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let source = r#"import {handler,pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State={gate:boolean; secret:Confidential<number,Team>; visible:number};
const run=handler<void,State>((_,s)=>{
    if(s.gate){if(s.secret>0)return;}
    s.visible=1;
});
export const App=pattern((s:PatternState<State>)=>({run:run(s)}));"#;
    fs::write(s.dir.path().join("mixed.tsx"), source).unwrap();
    for command in ["check", "save"] {
        let denied = s.run(2, &[command, space, "mixed.tsx", "--first"], 21);
        assert_eq!(denied["class"], "not-found");
        assert_eq!(denied["diagnostics"], json!([]));
    }
    let saved = s.ok(&["save", space, "mixed.tsx", "--first"]);
    assert_eq!(saved["status"], "committed");
    assert_eq!(saved["revision"], 1);
    assert!(saved["receipt"].is_object());
    assert!(saved["receipt"].get("position").is_none());
    fs::write(s.dir.path().join("lock"), saved["lock"].as_str().unwrap()).unwrap();
    let checked = s.ok(&[
        "check",
        space,
        "mixed.tsx",
        "--lock",
        "lock",
        "--revision",
        "1",
    ]);
    assert_eq!(checked["status"], "checked");
    assert!(checked["receipt"].is_null());
    assert_eq!(checked["plan_hash"], saved["plan_hash"]);
    assert_eq!(checked["diagnostics"], saved["diagnostics"]);
    let notices = checked["diagnostics"].as_array().unwrap();
    assert_eq!(notices.len(), 1, "{checked}");
    let notice = &notices[0];
    assert_eq!(notice["rule"], "D18");
    assert_eq!(notice["severity"], "Notice");
    assert_eq!(notice["file"], "mixed.tsx");
    assert_eq!(notice["line"], 6);
    assert!(notice["message"].as_str().unwrap().contains("secret"));

    let replay = s.ok(&["replay", saved["client_event_id"].as_str().unwrap()]);
    assert_eq!(replay["revision"], 1);
    assert_eq!(replay["plan_hash"], saved["plan_hash"]);
    assert_eq!(replay["receipt"], saved["receipt"]);
    assert_eq!(replay["diagnostics"], json!([]));
}

#[test]
fn a_button_that_waits_for_the_server_is_a_notice_on_check_and_save() {
    let s = Server::start();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let source = r#"import {handler,pattern,UI,type PatternState,type Default} from '@commonfabric/pattern-language';
type State={items:Default<{name:string}[],[]>};
const add=handler<void,State>((_,s,ctx)=>{if(ctx.random()<0.5)s.items.push({name:"Ada"});});
export const App=pattern((s:PatternState<State>)=>({[UI]:<button onClick={add(s)}>Add</button>}));"#;
    fs::write(s.dir.path().join("names.tsx"), source).unwrap();
    for command in ["check", "save"] {
        let reply = s.ok(&[command, space, "names.tsx", "--first"]);
        let notices = reply["diagnostics"].as_array().unwrap();
        assert!(
            notices.iter().any(|notice| {
                notice["rule"] == "CLIENT-50"
                    && notice["severity"] == "Notice"
                    && notice["file"] == "names.tsx"
                    && notice["line"] == 4
            }),
            "{reply}"
        );
    }
}

#[test]
fn a_source_only_edit_invalidates_the_revision_for_check_and_save() {
    let s = Server::start();
    let (space, first) = release_fixture(&s);
    let path = s.dir.path().join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    let edited = format!("{original}\n// List of donuts.\n");
    fs::write(&path, &edited).unwrap();
    let next = s.ok(&[
        "save",
        &space,
        "main.tsx",
        "--lock",
        "lock",
        "--expect-revision",
        "1",
    ]);
    assert_eq!(next["revision"], 2);
    assert_eq!(next["plan_hash"], first["plan_hash"]);
    fs::write(&path, original).unwrap();
    for command in ["check", "save"] {
        let args = [
            command,
            &space,
            "main.tsx",
            "--lock",
            "lock",
            "--expect-revision",
            "1",
            "--json",
        ];
        let refused = s.run(1, &args, 26);
        assert_eq!(refused["class"], "guard");
        assert_eq!(refused["revision"], 2);
        assert_eq!(
            refused["message"],
            "Revision mismatch. The installed source is unchanged."
        );
        assert_eq!(
            fs::read_to_string(s.dir.path().join("lock")).unwrap(),
            next["lock"]
        );
    }
    let source = s.ok(&["source", &space, next["plan_hash"].as_str().unwrap()]);
    assert_eq!(source["modules"]["main.tsx"], edited);
    assert_eq!(field(&s.ok(&["lineages", &space]), "3"), 2);
}

#[test]
fn a_save_that_got_no_answer_is_sent_again_and_gives_its_result() {
    let s = Server::start();
    let (space, first) = release_fixture(&s);
    let dir = s.dir.path();
    let path = dir.join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{original}\n// List of donuts.\n")).unwrap();
    let save = ["save", &space, "main.tsx", "--lock", "lock", "--revision"];
    let save = [&save[..], &["1"]].concat();
    let saved = s.ok(&save);
    assert_eq!(saved["revision"], 2);
    // The answer did not arrive: nothing on this side knows of the save.
    let receipt = dir
        .join("journal")
        .join(saved["client_event_id"].as_str().unwrap())
        .with_extension("receipt");
    let forget_files = || {
        fs::write(dir.join("lock"), first["lock"].as_str().unwrap()).unwrap();
        fs::remove_file(dir.join("lock.revisions")).unwrap();
    };
    fs::remove_file(&receipt).unwrap();
    forget_files();
    let again = s.ok(&save);
    for field in ["client_event_id", "revision", "plan_hash", "lock"] {
        assert_eq!(again[field], saved[field], "{field}");
    }
    assert_eq!(
        fs::read_to_string(dir.join("lock")).unwrap(),
        saved["lock"].as_str().unwrap()
    );
    assert_eq!(field(&s.ok(&["lineages", &space]), "3"), 2);

    // `cf outcome` stores the answer and leaves the lock as it was.
    fs::remove_file(&receipt).unwrap();
    forget_files();
    let id = saved["client_event_id"].as_str().unwrap();
    assert_eq!(s.ok(&["outcome", id])["status"], "committed");
    assert_eq!(s.ok(&save)["client_event_id"], id);
    assert_eq!(
        fs::read_to_string(dir.join("lock")).unwrap(),
        saved["lock"].as_str().unwrap()
    );

    // The stored answer also counts when the server can no longer be asked.
    make_old(&receipt.with_extension("entry"));
    forget_files();
    assert_eq!(s.ok(&save)["client_event_id"], id);
    assert_eq!(
        fs::read_to_string(dir.join("lock")).unwrap(),
        saved["lock"].as_str().unwrap()
    );

    // Other source, another caller's event and another person do not get it.
    fs::remove_file(&receipt).unwrap();
    forget_files();
    let id = "77".repeat(32);
    let named = [&["--event-id", &id], &save[..]].concat();
    assert_eq!(s.run(1, &named, 26)["revision"], 2);
    s.ok(&["grant", &space, &did(2), "owner", "--confirm-stdin"]);
    assert_eq!(s.run(2, &save, 26)["revision"], 2);
    fs::write(&path, format!("{original}\n// List of cakes.\n")).unwrap();
    assert_eq!(s.run(1, &save, 26)["revision"], 2);
    assert_eq!(field(&s.ok(&["lineages", &space]), "3"), 2);
}

#[test]
fn a_save_refused_for_a_missing_right_succeeds_after_the_grant() {
    let s = Server::start();
    let (space, _) = release_fixture(&s);
    let path = s.dir.path().join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{original}\n// List of donuts.\n")).unwrap();
    s.ok(&["grant", &space, &did(2), "reader", "--confirm-stdin"]);
    let save = ["save", &space, "main.tsx", "--lock", "lock", "--revision"];
    let save = [&save[..], &["1"]].concat();
    let refused = s.command(2, &save).output().unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    s.ok(&["grant", &space, &did(2), "owner", "--confirm-stdin"]);
    assert_eq!(s.run(2, &save, 0)["revision"], 2);
}

/// The one journaled request that has no receipt.
fn unanswered_entry(server: &Server) -> PathBuf {
    let entries = fs::read_dir(server.dir.path().join("journal")).unwrap();
    let mut entries = entries.map(|entry| entry.unwrap().path()).filter(|path| {
        path.extension().is_some_and(|e| e == "entry") && !path.with_extension("receipt").exists()
    });
    let entry = entries.next().unwrap();
    assert_eq!(entries.next(), None);
    entry
}

#[test]
fn a_save_without_an_answer_installs_once_if_the_server_never_got_it() {
    let s = Server::start();
    let (space, _) = release_fixture(&s);
    let path = s.dir.path().join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{original}\n// List of donuts.\n")).unwrap();
    let save = ["save", &space, "main.tsx", "--lock", "lock", "--revision"];
    let save = [&save[..], &["1"]].concat();
    s.ok(&["grant", &space, &did(2), "reader", "--confirm-stdin"]);
    // The server keeps nothing of a save that it refuses for a missing right.
    let refused = s.command(2, &save).output().unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    for file in fs::read_dir(s.dir.path().join("journal")).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_some_and(|e| e == "receipt")
            && fs::read_to_string(&file).unwrap().contains("refused")
        {
            fs::remove_file(file).unwrap();
        }
    }
    let entry = unanswered_entry(&s);
    s.ok(&["grant", &space, &did(2), "owner", "--confirm-stdin"]);
    let saved = s.run(2, &save, 0);
    assert_eq!(saved["revision"], 2);
    assert_eq!(
        saved["client_event_id"],
        entry.file_stem().unwrap().to_str().unwrap()
    );
}

/// Moves a journaled request to a time that the server keeps nothing of.
fn make_old(entry: &Path) {
    // The time follows the header, the request with its length, and the event.
    let mut bytes = fs::read(entry).unwrap();
    let request = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let time = 8 + request + 32;
    bytes[time..time + 8].copy_from_slice(&1_u64.to_le_bytes());
    fs::write(entry, bytes).unwrap();
}

#[test]
fn a_save_whose_answer_is_too_old_to_ask_for_is_a_new_one_and_says_so() {
    let s = Server::start();
    let (space, first) = release_fixture(&s);
    let path = s.dir.path().join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{original}\n// List of donuts.\n")).unwrap();
    let save = ["save", &space, "main.tsx", "--lock", "lock", "--revision"];
    let save = [&save[..], &["1"]].concat();
    let saved = s.ok(&save);
    let id = saved["client_event_id"].as_str().unwrap();
    let entry = s.dir.path().join("journal").join(id);
    fs::remove_file(entry.with_extension("receipt")).unwrap();
    fs::write(s.dir.path().join("lock"), first["lock"].as_str().unwrap()).unwrap();
    make_old(&entry.with_extension("entry"));

    // It says so each time.
    for _ in 0..2 {
        let refused = s.run(1, &save, 26);
        assert_ne!(refused["client_event_id"], id);
        assert_eq!(refused["unanswered"], id);
        let message = refused["message"].as_str().unwrap();
        assert!(message.contains("got no answer"), "{message}");
    }
    assert_eq!(field(&s.ok(&["lineages", &space]), "3"), 2);
}

/// The server keeps a refusal over the revision, but not the revision that it
/// had then.
#[test]
fn a_save_without_an_answer_that_was_refused_for_its_revision_gives_the_new_one() {
    let s = Server::start();
    let (space, _) = release_fixture(&s);
    let dir = s.dir.path();
    let path = dir.join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    fs::copy(dir.join("lock"), dir.join("theirs")).unwrap();
    let save = |comment: &str, lock: &str, exit| {
        fs::write(&path, format!("{original}\n// {comment}\n")).unwrap();
        let args = [
            "save",
            &space,
            "main.tsx",
            "--revision",
            "1",
            "--lock",
            lock,
        ];
        s.run(1, &args, exit)
    };
    assert_eq!(save("Theirs.", "theirs", 0)["revision"], 2);
    let refused = save("Mine.", "lock", 26);
    let id = refused["client_event_id"].as_str().unwrap();
    let receipt = dir.join("journal").join(id).with_extension("receipt");
    fs::remove_file(receipt).unwrap();
    let again = save("Mine.", "lock", 26);
    assert_eq!(again["revision"], 2);
    assert_eq!(again["unanswered"], Value::Null);
    assert_eq!(
        again["message"],
        "Revision mismatch. The installed source is unchanged."
    );
}

/// Writes `main.tsx` in a working copy. `body` changes the handler and leaves
/// every declaration, and so the lock, as it is.
fn edit_handler(server: &Server, copy: &str, body: &str) {
    let dir = server.dir.path().join(copy);
    fs::create_dir_all(&dir).unwrap();
    let source = MAIN
        .replace("./api", "@commonfabric/pattern-language")
        .replace(
            "push({title})",
            &format!("push({{title:title+\"{body}\"}})"),
        );
    fs::write(dir.join("main.tsx"), source).unwrap();
}

#[test]
fn a_save_is_refused_after_another_working_copy_saved_a_handler_body() {
    let s = Server::start();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let mine = ["save", space, "mine/main.tsx", "--lock", "mine/lock"];
    edit_handler(&s, "mine", " by me");
    assert_eq!(s.ok(&mine)["revision"], 1);

    edit_handler(&s, "theirs", " by them");
    let lock = fs::read_to_string(s.dir.path().join("mine/lock")).unwrap();
    fs::write(s.dir.path().join("theirs/lock"), &lock).unwrap();
    let theirs = ["save", space, "theirs/main.tsx", "--lock", "theirs/lock"];
    let other = s.ok(&[&theirs[..], &["--revision", "1"]].concat());
    assert_eq!(other["revision"], 2);
    assert_eq!(other["lock"], lock);

    edit_handler(&s, "mine", " by me again");
    let check = [&["check"], &mine[1..]].concat();
    let watch = [&mine[..], &["--watch"]].concat();
    for args in [&mine[..], &check, &watch] {
        let refused = s.run(1, args, 26);
        assert_eq!(refused["class"], "guard", "{refused}");
        assert_eq!(refused["revision"], 2);
    }
    let source = s.ok(&["source", space, other["plan_hash"].as_str().unwrap()]);
    assert_eq!(
        source["modules"]["main.tsx"],
        fs::read_to_string(s.dir.path().join("theirs/main.tsx")).unwrap()
    );
    assert_eq!(field(&s.ok(&["lineages", space]), "3"), 2);

    // Naming the revision read is enough once. Later saves follow from it.
    assert_eq!(
        s.ok(&[&mine[..], &["--revision", "2"]].concat())["revision"],
        3
    );
    edit_handler(&s, "mine", " by me at last");
    assert_eq!(s.ok(&mine)["revision"], 4);
    assert_eq!(s.run(1, &theirs, 26)["revision"], 4);
}

#[test]
fn a_lock_without_a_recorded_revision_saves_only_into_a_space_without_the_lineage() {
    let s = Server::start();
    let (space, _) = release_fixture(&s);
    for command in ["check", "save"] {
        let args = [command, &space, "main.tsx", "--lock", "lock"];
        let (refused, stderr) = s.run_with_stderr(1, &args, 26);
        assert_eq!(refused["class"], "guard", "{refused}");
        assert_eq!(refused["revision"], Value::Null);
        let message = refused["message"].as_str().unwrap();
        assert!(message.contains("--revision"), "{message}");
        assert!(stderr.contains(message), "{stderr}");
    }
    assert_eq!(field(&s.ok(&["lineages", &space]), "3"), 1);
    let created = s.ok(&["create"]);
    let other = created["address"].as_str().unwrap();
    for revision in [1, 2] {
        let saved = s.ok(&["save", other, "main.tsx", "--lock", "lock"]);
        assert_eq!(saved["revision"], revision);
    }
    // The other space's record says nothing about this one.
    s.run(1, &["save", &space, "main.tsx", "--lock", "lock"], 26);
}

#[test]
fn check_and_save_identify_an_incompatible_upgrade_and_preserve_the_source() {
    let s = Server::start();
    let (space, first) = release_fixture(&s);
    let path = s.dir.path().join("main.tsx");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.replace("title:string", "title:number")).unwrap();
    for command in ["check", "save"] {
        let args = [
            command,
            &space,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--revision",
            "1",
            "--json",
        ];
        let rejected = s.run(1, &args, 4);
        assert_eq!(rejected["diagnostics"][0]["rule"], "upgrade", "{rejected}");
        assert_eq!(rejected["class"], "incompatible", "{rejected}");
        assert!(
            rejected["message"]
                .as_str()
                .unwrap()
                .contains("installed source is unchanged")
        );
        assert_eq!(
            fs::read_to_string(s.dir.path().join("lock")).unwrap(),
            first["lock"]
        );
    }
    let installed = s.ok(&["lineages", &space]);
    assert_eq!(field(&installed, "2"), first["plan_hash"]);
    assert_eq!(field(&installed, "3"), 1);
}

#[test]
fn confirmed_field_edits_upgrade_the_same_lineage() {
    const V1: &str = r#"import {pattern,type PatternState,type Default} from "@commonfabric/pattern-language";
type Person = {name:string; profile:Default<string,"">; alias:Default<string,"">};
type State = {people:Default<Person[],[]>};
export const Poll = pattern((s:PatternState<State>)=>({count:s.people.length}));
"#;
    let s = unified_server();
    let entry = s.dir.path().join("poll.ts");
    for flag in ["--retire", "--rename"] {
        let created = s.ok(&["create"]);
        let space = created["address"].as_str().unwrap();
        let file = format!("{}.lock", flag.trim_start_matches('-'));
        let path = s.dir.path().join(&file);
        fs::write(&entry, V1).unwrap();
        let first = s.ok(&["save", space, "poll.ts", "--lock", &file]);
        assert_eq!(first["revision"], 1);
        let original = fs::read_to_string(&path).unwrap();
        let lock: Value = serde_json::from_str(&original).unwrap();
        let relation = lock["relations"]["active"]["entry#Poll.people"]
            .as_u64()
            .unwrap()
            .to_string();
        let old = &lock["fields"][&relation]["active"]["profile"];
        assert!(old.is_number());
        let alias = &lock["fields"][&relation]["active"]["alias"];
        assert!(alias.is_number());
        fs::write(
            &entry,
            V1.replace("profile", "principal").replace("alias", "email"),
        )
        .unwrap();
        let section = format!("fields/{relation}");
        let edit = if flag == "--rename" {
            format!("{section}:profile=principal")
        } else {
            format!("{section}:profile")
        };
        for command in ["check", "save"] {
            let args = [command, space, "poll.ts", "--lock", &file, "--update-lock"];
            let rejected = s.run(1, &args, 4);
            let diagnostic = &rejected["diagnostics"][0];
            assert_eq!(diagnostic["rule"], "PLAN-11", "{rejected}");
            for name in [&section, "profile", "principal"] {
                assert!(diagnostic["message"].as_str().unwrap().contains(name));
            }
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            // One confirmed change leaves another ambiguous removal in the same scope.
            let partial = [args.as_slice(), &[flag, &edit]].concat();
            let rejected = s.run(1, &partial, 4);
            assert_eq!(rejected["diagnostics"][0]["rule"], "PLAN-11", "{rejected}");
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            let result = s.ok(&[
                partial.as_slice(),
                &["--retire", &format!("{section}:alias")],
            ]
            .concat());
            if command == "check" {
                assert_eq!(result["status"], "checked");
                assert_eq!(fs::read_to_string(&path).unwrap(), original);
                continue;
            }
            assert_eq!(result["lineage"], first["lineage"]);
            assert_eq!(result["revision"], 2);
            let updated: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let fields = &updated["fields"][&relation];
            let new = &fields["active"]["principal"];
            assert!(new.is_number());
            assert!(fields["active"]["email"].is_number());
            assert_ne!(fields["active"]["email"], *alias);
            let retired = fields["retired"].as_array().unwrap();
            assert!(retired.contains(alias));
            if flag == "--rename" {
                assert_eq!(new, old);
                assert_eq!(retired.len(), 1);
            } else {
                assert_ne!(new, old);
                assert!(retired.contains(old));
                assert_eq!(retired.len(), 2);
            }
        }
    }
}

#[test]
fn owner_invitation_link_grants_membership_management() {
    let s = Server::start();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let instance = created["space_instance"].as_str().unwrap();
    let secret = hex::encode([7; 32]);
    let expires = (now() + 60000).to_string();
    let args = [
        "invite",
        space,
        "owner",
        "--expires",
        &expires,
        "--secret",
        &secret,
        "--uses",
        "2",
        "--confirm-stdin",
    ];
    let (issued, review) = s.run_with_stderr(1, &args, 0);
    assert!(review.contains("owner"));
    let id = issued["invitation"].as_str().unwrap();
    let preview = s.run(2, &["preview", instance, id, "--secret", &secret], 0);
    assert_eq!(preview["preview"]["role"], "owner");
    s.run(2, &["redeem", instance, id, "--secret", &secret], 0);
    s.run(2, &["withdraw", space, id], 0);
    s.run(2, &args, 0);
}

#[test]
fn invitation_previews_display_the_issuers_claims() {
    let s = Server::start();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let instance = created["space_instance"].as_str().unwrap();
    let recipient = did(2);
    let expires = (now() + 60000).to_string();
    let args = [
        "invite",
        space,
        "reader",
        "--expires",
        &expires,
        "--addressee",
        &recipient,
        "--confirm-stdin",
    ];
    for flag in ["--space-name", "--inviter-name"] {
        s.run(1, &[&args[..], &[flag, &"é".repeat(201)]].concat(), 26);
    }
    let names = [
        "--space-name",
        "Café",
        "--inviter-name",
        "Renée",
        "--note",
        "Welcome",
    ];
    let (invite, review) = s.run_with_stderr(1, &[&args[..], &names].concat(), 0);
    assert!(review.contains("Café") && review.contains("Renée"));
    let replay = s.ok(&["replay", invite["client_event_id"].as_str().unwrap()]);
    assert_eq!(replay["invitation"], invite["invitation"]);
    let id = invite["invitation"].as_str().unwrap();
    let preview = s.run(2, &["preview", instance, id, "--json"], 0);
    let terms = &preview["preview"];
    assert_eq!(terms["issuer"], did(1));
    assert_eq!(terms["space_name"], "Café");
    assert_eq!(terms["inviter_name"], "Renée");
    assert_eq!(terms["note"], "Welcome");
    let output = s
        .command(2, &["preview", instance, id, "--text"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(&did(1)) && text.contains("Café") && text.contains("Renée"));
}

#[test]
fn t_ident_11_explicit_profile_control_opens_a_session_as_the_profile() {
    use commonfabric_core_identity::Delegation;
    let s = Server::start();
    let created = s.ok(&["create", "--home"]);
    let home = created["address"].as_str().unwrap();
    let person = did(2);
    let issue = [
        "delegation",
        "issue",
        home,
        &person,
        "--out",
        "profile.link",
    ];
    let path = s.dir.path().join("profile.link");
    for flags in [
        &[][..],
        &["--no-expiry", "--acts-for"],
        &["--no-expiry", "--expires", "1"],
        &["--no-expiry", "--grant-scope", r#"{"further":false}"#],
    ] {
        let result = s.command(1, &issue).args(flags).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(!path.exists());
    }
    s.run(
        1,
        &[
            "delegation",
            "issue",
            home,
            &did(1),
            "--out",
            "profile.link",
            "--no-expiry",
        ],
        2,
    );
    assert!(!path.exists());
    let earliest = now().saturating_sub(60_000) / 1000 * 1000;
    s.ok(&[&issue[..], &["--no-expiry"]].concat());
    let bytes = fs::read(path).unwrap();
    let control = Delegation::decode(&bytes).unwrap();
    let latest = now().saturating_sub(60_000) / 1000 * 1000;
    assert!((earliest..=latest).contains(&control.not_before));
    assert_eq!(control.not_before % 1000, 0);
    assert_eq!(control.expires, None);
    assert_eq!(control.delegate.as_str(), person);
    control
        .verify_control(&did(1).parse().unwrap(), now())
        .unwrap();
    assert_eq!(control.encode().unwrap(), bytes);
    s.run(2, &["members", home], 11);
    s.run(2, &["members", home, "--delegation", "profile.link"], 0);
}

#[test]
fn an_agent_delegation_lasts_30_days_by_default_and_ends_when_revoked() {
    use commonfabric_core_identity::{Delegation, Kind};
    let s = Server::start();
    let created = s.ok(&["create", "--home"]);
    let home = created["address"].as_str().unwrap();
    let agent = did(2);
    s.ok(&[
        "delegation",
        "issue",
        home,
        &agent,
        "--acts-for",
        "--out",
        "agent.link",
    ]);
    let link = Delegation::decode(&fs::read(s.dir.path().join("agent.link")).unwrap()).unwrap();
    assert_eq!(link.kind, Kind::ActsFor);
    assert_eq!(link.expires, Some(link.not_before + 30 * 86_400_000));
    let read = ["members", home, "--delegation", "agent.link"];
    s.run(2, &read, 0);
    s.ok(&["delegation", "revoke", home, &hex::encode(link.id)]);
    let refused = s.command(2, &read).output().unwrap();
    assert!(!refused.status.success());
}

#[test]
fn a_delegation_that_the_home_does_not_record_leaves_no_file() {
    let s = Server::start();
    let agent = did(2);
    let authority = s.origin.strip_prefix("ws://").unwrap();
    let home = &format!("cf://{authority}/{}", did(1));
    let issue = [
        "delegation",
        "issue",
        home,
        &agent,
        "--acts-for",
        "--out",
        "agent.link",
    ];
    // The home does not exist yet.
    s.run(1, &issue, 11);
    assert!(!s.dir.path().join("agent.link").exists());
    assert_eq!(s.ok(&["create", "--home"])["address"], **home);
    let end = (now() + 40 * 86_400_000).to_string();
    let refused = s.run(1, &[&issue[..], &["--expires", &end]].concat(), 28);
    assert_eq!(refused["class"], "budget");
    assert_eq!(
        refused["detail"]["Limit"]["limit"],
        "delegation-lifetime-ms"
    );
    assert_eq!(refused["detail"]["Limit"]["value"], 30_u64 * 86_400_000);
    assert!(!s.dir.path().join("agent.link").exists());
    s.ok(&issue);
    s.run(2, &["members", home, "--delegation", "agent.link"], 0);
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
    s.ok(&["grant", space, &did(2), "reader", "--confirm-stdin"]);
    let refused = |plan: &str| {
        let mut reply = s.run(2, &["source", space, plan], 3);
        assert_eq!(reply["status"], "refused");
        assert_eq!(reply["plan_hash"].take(), plan);
        reply
    };
    let unused = refused(hash);
    assert_eq!(unused, refused(&"00".repeat(32)));
    s.ok(&["revoke", space, &did(2), "--confirm-stdin"]);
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
    let position = newest_position(&s, space);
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
    assert_eq!(field, "title");
    let args = json!({"title":"added"}).to_string();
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
    assert_eq!(reply["status"], "committed");
    let delta = next();
    assert_eq!(delta["status"], "delta");
    assert_eq!(scalar(&delta), &json!(1.0));
    assert!(!delta["projection"].as_str().unwrap().is_empty());
    drop(follow);
    let id = reply["client_event_id"].as_str().unwrap();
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
    fs::remove_file(dir.join("journal").join(format!("{id}.receipt"))).unwrap();
    let pending = s.ok(&["journal", "--pending"]);
    let record = &pending["entries"][0];
    assert_eq!(record["client_event_id"], id);
    assert_eq!(record["target"], verb);
    assert_eq!(record["verb"], "add");
    assert!(record["timestamp"].is_u64());
    assert!(record.get("args").is_none());
    assert!(record.get("request").is_none());
    s.run(2, &["outcome", id], 2);
    assert!(reply["minted"].is_array());
    assert_eq!(s.ok(&["outcome", id])["minted"], reply["minted"]);
    assert_eq!(s.ok(&["replay", id])["minted"], reply["minted"]);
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
    let mut piped = s
        .command(1, &["grant", space, &did(2), "reader"])
        .arg("--confirm-stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    piped.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    assert_eq!(piped.wait_with_output().unwrap().status.code(), Some(27));
    s.run(2, &["resolve", space], 11);
    s.ok(&["grant", space, &did(2), "reader", "--confirm-stdin"]);
    s.run(2, &["read", &view], 0);
    let read = s.run(2, &["source", space, hash], 0);
    assert_eq!(read["modules"], source["modules"]);
    assert_eq!(read["lock"], saved["lock"]);
    assert_eq!(read["revision"], 1);
    assert_eq!(read["debug"], source["debug"]);
    assert!(
        !hex::decode(read["debug"].as_str().unwrap())
            .unwrap()
            .is_empty()
    );
    let call = s.run(2, &["call", &verb, &args], 30);
    assert_eq!(call["class"], "role");
    assert_eq!(scalar(&s.run(2, &["read", &view], 0)), &json!(0.0));
    s.ok(&["revoke", space, &did(2), "--confirm-stdin"]);
    s.run(2, &["resolve", space], 11);
    assert_eq!(refused(hash), unused);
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
    let unnamed = s.run(2, &["preview", reserved, gift], 0);
    assert_eq!(unnamed["preview"]["issuer"], did(1));
    assert!(unnamed["preview"].get("space_name").is_none());
    assert!(unnamed["preview"].get("inviter_name").is_none());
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
        0,
    );
    s.run(
        2,
        &[
            "read",
            &format!("{space}/~space/changes"),
            "--delegation",
            "link",
            "--scope",
            r#"{"role":"reader"}"#,
        ],
        11,
    );
    let changes = format!("{space}/~space/changes");
    assert_eq!(s.ok(&["read", &changes, "--count", "1"])["more"], true);
    assert_eq!(s.ok(&["read", &changes])["more"], false);
    let revoked = || {
        let listed = s.ok(&["delegation", "list", home]);
        assert_eq!(listed["more"], false);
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
    let branch = s.ok(&["branch", space, &position]);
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
    let second = s.ok(&["branch", space, &position]);
    s.ok(&["merge", space, &second["branch"].to_string()]);
    s.ok(&["recover", space, &position]);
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
    for (setting, listed) in [("never-relax", json!(true)), ("allow", Value::Null)] {
        let reply = s.ok(&["runtime-updates", space, lineage, setting]);
        assert_eq!(reply["status"], "committed", "{reply}");
        let lineages = s.ok(&["lineages", space]);
        assert_eq!(self::field(&lineages, "10"), listed);
    }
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
fn deleting_an_empty_space_needs_confirmation() {
    let s = Server::start();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    s.run(1, &["delete", space], 27);
    s.ok(&["members", space]);
    let (_, prompt) = s.run_with_stderr(1, &["delete", space, "--confirm-stdin"], 0);
    assert!(prompt.contains("Type yes"));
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

fn release_fixture(server: &Server) -> (String, Value) {
    let space = server.ok(&["create"])["address"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(
        server.dir.path().join("main.tsx"),
        MAIN.replace("./api", "@commonfabric/pattern-language"),
    )
    .unwrap();
    let saved = server.ok(&["save", &space, "main.tsx", "--first"]);
    fs::write(
        server.dir.path().join("lock"),
        saved["lock"].as_str().unwrap(),
    )
    .unwrap();
    (space, saved)
}

/// Uses the exported argument name assigned by the compiler.
fn append_item(server: &Server, instance: &str, title: &str) {
    let description = server.ok(&["describe", instance]);
    let add = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "add")
        .unwrap();
    let name = add["event"]["record"][0]["name"].as_str().unwrap();
    server.ok(&[
        "call",
        &format!("{instance}/add"),
        &json!({name:title}).to_string(),
    ]);
}

/// The newest position in the space's history, which only an owner may list.
fn newest_position(s: &Server, space: &str) -> String {
    let listed = s.ok(&["history", space]);
    assert_eq!(listed["more"], false);
    let edits = listed["edits"].as_array().unwrap().iter();
    let positions = edits.filter_map(|e| e["fields"]["1"].as_i64());
    positions.max().unwrap().to_string()
}

fn field(reply: &Value, index: &str) -> Value {
    reply["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["op"] == "update")
        .unwrap()["fields"][index]
        .clone()
}

#[test]
fn keeping_source_requires_the_publisher_to_offer_the_bundle() {
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    fs::write(s.dir.path().join("contacts.json"), r#"["Ada"]"#).unwrap();
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    let hash = saved["plan_hash"].as_str().unwrap();
    let bundle = s.ok(&["source", &source, hash]);
    let modules = bundle["modules"].as_object().unwrap();
    assert_eq!(modules.len(), 1);
    assert!(modules.contains_key("main.tsx"));
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    let follower = s.ok(&["create"]);
    let space = follower["address"].as_str().unwrap();
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "auto",
        "--hold-ms",
        "0",
        "--keep-source",
    ]);
    s.ok(&["wake-followers", &source, lineage]);
    assert_eq!(field(&s.ok(&["lineages", space]), "2"), hash);
    assert_eq!(
        s.run(1, &["source", space, hash], 12)["status"],
        "no-source"
    );
}

#[test]
fn t_follow_2_4_16_and_t_life_14_signed_publication_needs_an_active_follow() {
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    let follower = s.ok(&["create"]);
    let space = follower["address"].as_str().unwrap();
    assert_eq!(s.ok(&["publications", &source])["rows"], json!([]));
    s.ok(&[
        "publish",
        &source,
        lineage,
        "--audience",
        "everyone",
        "--offer-source",
    ]);
    assert_eq!(
        field(&s.ok(&["publications", &source]), "5"),
        saved["plan_hash"]
    );
    assert!(field(&s.ok(&["releases", &source, lineage]), "1").is_string());
    assert!(field(&s.run(2, &["releases", &source, lineage], 0), "1").is_string());
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 0);
    assert_eq!(
        s.run(1, &["apply", space, lineage, "1"], 26)["class"],
        "guard"
    );
    assert_eq!(
        s.run(2, &["wake-followers", &source, lineage], 1)["message"],
        "Server returned 403 Forbidden"
    );
    assert_eq!(
        s.ok(&["read", &format!("{space}/~space/lineages")])["rows"],
        json!([])
    );
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "auto",
        "--hold-ms",
        "0",
        "--keep-source",
    ]);
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 1);
    let follows = s.ok(&["follows", space]);
    assert_eq!(field(&follows, "17"), "current", "{follows}");
    assert_eq!(field(&follows, "16").as_array().unwrap().len(), 1);
    assert_eq!(
        field(&s.ok(&["read", &format!("{space}/~space/lineages")]), "2"),
        saved["plan_hash"]
    );
    assert_eq!(
        s.ok(&["source", space, saved["plan_hash"].as_str().unwrap()])["lock"],
        saved["lock"]
    );
    assert_eq!(
        s.run(1, &["forget", &source, lineage], 26)["class"],
        "guard"
    );
    s.run(
        1,
        &[
            "save",
            space,
            "main.tsx",
            "--lock",
            "lock",
            "--revision",
            "1",
        ],
        26,
    );
    s.ok(&[
        "check",
        space,
        "main.tsx",
        "--lock",
        "lock",
        "--revision",
        "1",
    ]);
    let app = s.ok(&["instantiate", space, lineage]);
    let address = app["instance"].as_str().unwrap();
    assert_eq!(
        s.ok(&["describe", address])["plan_hash"],
        saved["plan_hash"]
    );
    append_item(&s, address, "first");
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{address}/count")])),
        &json!(1.0)
    );
    s.ok(&["unfollow", space, lineage]);
    s.ok(&[
        "save",
        space,
        "main.tsx",
        "--lock",
        "lock",
        "--revision",
        "1",
    ]);
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 0);
    inspect_upgrade(s, space, &source, 0);
}

fn inspect_upgrade(mut s: Server, space: &str, source: &str, index: usize) {
    if let Some(decoder) = std::env::var_os("CF_INSPECTOR") {
        if s._process.0.try_wait().unwrap().is_none() {
            s._process.0.kill().unwrap();
            s._process.0.wait().unwrap();
        }
        let output = Command::new(decoder)
            .arg(s.database(space))
            .arg(did(9))
            .arg(s.database(source))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            report["upgradeRecords"][index]["valid"], true,
            "{}",
            report["upgradeRecords"]
        );
    }
}

#[test]
fn t_follow_3_8_11_12_mirror_and_owner_apply() {
    let secret = hex::encode([91u8; 32]);
    let (origin, address) = Server::configured_peer(8, 9, &secret);
    let (source, saved) = release_fixture(&origin);
    let lineage = saved["lineage"].as_str().unwrap();
    let source_id = source.rsplit('/').next().unwrap();
    let s = Server::configured(
        9,
        json!({"operators":[did(1)],"peers":[{"connect":address,"server":did(8),"secret":secret,"sources":[source_id]}]}),
    );
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    origin.ok(&["publish", &source, lineage, "--audience", "members"]);
    assert_eq!(
        origin.run(2, &["releases", &source, lineage], 11),
        origin.run(2, &["releases", &source, &"00".repeat(32)], 11)
    );
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "review",
        "--hold-ms",
        "0",
    ]);
    let position = newest_position(&s, space);
    assert_eq!(
        s.run(1, &["wake-followers", &source, lineage], 15)["states"],
        json!({"staged":1})
    );
    let view = s.ok(&["follows", space]);
    assert_eq!(field(&view, "17"), "staged");
    let staged_difference = field(&view, "19");
    assert!(staged_difference.is_string());
    assert_eq!(
        s.ok(&["read", &format!("{space}/~space/lineages")])["rows"],
        json!([])
    );
    let branch = s.ok(&["branch", space, &position]);
    let id = branch["branch"].to_string();
    s.ok(&["apply", space, lineage, "1", "--branch", &id]);
    assert_eq!(
        field(
            &s.ok(&["read", &format!("{space}/~space/lineages"), "--branch", &id]),
            "2"
        ),
        saved["plan_hash"]
    );
    assert_eq!(
        s.ok(&["read", &format!("{space}/~space/lineages")])["rows"],
        json!([])
    );
    s.ok(&["apply", space, lineage, "1"]);
    assert_eq!(
        field(&s.ok(&["follows", space]), "16")
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // T-FOLLOW-9. The server signs exactly the difference it showed
    // to the reviewing owner before branch rehearsal and installation.
    let upgrades = field(&s.ok(&["follows", space]), "16");
    let bytes = hex::decode(upgrades[0].as_str().unwrap()).unwrap();
    use commonfabric_core_identity::releases::{SignedStatement, Statement, verify_statement};
    let signed = SignedStatement::decode(&bytes).unwrap();
    verify_statement(&signed, None, SigningKey::from_seed(&[9; 32]).did(), 0).unwrap();
    let Statement::Upgrade(record) = signed.statement else {
        panic!("Expected an upgrade")
    };
    assert_eq!(staged_difference, hex::encode(record.difference));
    assert_eq!(record.number, 1);
    // Neither an operator wake nor an apply causes these transitions.
    // Allow the two-second poll interval and a five-second socket lease.
    let observe = |state: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
        loop {
            let row = s.ok(&["follows", space]);
            if field(&row, "17") == state {
                return row;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Expected {state}, got {}",
                field(&row, "17")
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    origin.ok(&["publish", &source, lineage]);
    let staged = observe("staged");
    assert_eq!(field(&staged, "22"), hex::encode(2_u64.to_le_bytes()));
    assert!(field(&staged, "19").is_string());
    origin.ok(&["retract", &source, lineage, "2", "--reason", "withdrawn"]);
    assert!(field(&observe("current"), "22").is_null());
    drop(origin);
    assert_eq!(
        s.run(1, &["wake-followers", &source, lineage], 15)["states"],
        json!({"unavailable":1})
    );
    assert_eq!(field(&s.ok(&["follows", space]), "17"), "unavailable");
    assert_eq!(
        field(&s.ok(&["read", &format!("{space}/~space/lineages")]), "2"),
        saved["plan_hash"]
    );
}

#[test]
fn t_follow_5_7_8_15_hold_retraction_and_replacement() {
    let mut s = Server::configured(9, json!({"operators":[did(1)]}));
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    let (next, other) = release_fixture(&s);
    let replacement = other["lineage"].as_str().unwrap();
    assert_ne!(lineage, replacement);
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    s.ok(&["publish", &next, replacement, "--audience", "everyone"]);
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "auto",
        "--hold-ms",
        "3600000",
    ]);
    assert_eq!(
        s.run(1, &["wake-followers", &source, lineage], 15)["states"],
        json!({"waiting":1})
    );
    assert_eq!(field(&s.ok(&["follows", space]), "17"), "waiting");
    s.ok(&["retract", &source, lineage, "1", "--reason", "revoked"]);
    s.ok(&["wake-followers", &source, lineage]);
    assert_eq!(
        s.ok(&["read", &format!("{space}/~space/lineages")])["rows"],
        json!([])
    );
    s.ok(&["publish", &source, lineage]);
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "auto",
        "--hold-ms",
        "0",
    ]);
    s.ok(&["wake-followers", &source, lineage]);
    assert_eq!(
        field(&s.ok(&["read", &format!("{space}/~space/lineages")]), "2"),
        saved["plan_hash"]
    );
    let app = s.ok(&["instantiate", space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    append_item(&s, &app, "preserve");
    let before = s.ok(&["read", &format!("{space}/~space/instances")])["rows"].clone();
    let verb = |plan: &Value| {
        let lock: Value = serde_json::from_str(plan["lock"].as_str().unwrap()).unwrap();
        lock["exports"]["active"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(k, _)| k.starts_with("verb:"))
            .unwrap()
            .1
            .as_u64()
            .unwrap()
    };
    let map = json!({"publisher":did(1),"number":1,"verbs":[[verb(&saved),verb(&other)]]});
    s.ok(&[
        "deprecate",
        &source,
        lineage,
        "--note",
        "use successor",
        "--replacement-source",
        &next,
        "--replacement-lineage",
        replacement,
        "--replacement-map",
        &map.to_string(),
    ]);
    s.ok(&["wake-followers", &source, lineage]);
    let heads = s.ok(&["read", &format!("{space}/~space/lineages")]);
    assert_eq!(heads["rows"].as_array().unwrap().len(), 2, "{heads}");
    assert_eq!(
        s.ok(&["read", &format!("{space}/~space/instances")])["rows"],
        before
    );
    assert_eq!(s.ok(&["describe", &app])["plan_hash"], saved["plan_hash"]);
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{app}/count")])),
        &json!(1.0)
    );
    let successor = s.ok(&["instantiate", space, replacement])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{successor}/count")])),
        &json!(0.0)
    );
    let home = s.ok(&["create", "--home"]);
    s.ok(&[
        "delegation",
        "issue",
        home["address"].as_str().unwrap(),
        &did(3),
        "--acts-for",
        "--expires",
        &(now() + 30000).to_string(),
        "--out",
        "paired",
    ]);
    let description = s.ok(&["describe", &successor]);
    let add = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "add")
        .unwrap();
    let arg = add["event"]["record"][0]["name"].as_str().unwrap();
    let call = |verb: &str, status| {
        let scope = json!({"role":"owner","verbs":[[lineage,verb]]});
        s.run(
            3,
            &[
                "call",
                &format!("{successor}/add"),
                &json!({arg:"independent"}).to_string(),
                "--delegation",
                "paired",
                "--scope",
                &scope.to_string(),
            ],
            status,
        )
    };
    call("other", 4);
    call("add", 0);
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{successor}/count")])),
        &json!(1.0)
    );
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{app}/count")])),
        &json!(1.0)
    );
    s.ok(&["hand-over", &source, lineage, &did(2)]);
    assert_eq!(
        s.run(1, &["wake-followers", &source, lineage], 15)["states"],
        json!({"suspended":1})
    );
    assert!(
        s.ok(&["follows", space])["edits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["fields"]["17"] == "suspended" && e["fields"]["3"] == true)
    );
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    inspect_upgrade(s, space, &next, 1);
}

#[test]
fn t_label_34_t_follow_6_7_10_14_removed_issuer_and_existing_rows() {
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let installed = s.ok(&["save", space, "main.tsx", "--lock", "lock", "--first"]);
    assert_eq!(installed["plan_hash"], saved["plan_hash"]);
    let mut instances = vec![];
    for _ in 0..3 {
        let row = s.ok(&["instantiate", space, lineage]);
        instances.push(row["instance"].as_str().unwrap().to_owned());
    }
    let app = &instances[0];
    let description = s.ok(&["describe", app]);
    let add = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "add")
        .unwrap();
    let name = add["event"]["record"][0]["name"].as_str().unwrap();
    let args = json!({name:"before"}).to_string();
    s.ok(&["call", &format!("{app}/add"), &args]);
    s.ok(&["grant", space, &did(2), "owner", "--confirm-stdin"]);
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "auto",
        "--hold-ms",
        "0",
    ]);
    s.run(2, &["revoke", space, &did(1), "--confirm-stdin"], 0);
    let updated = MAIN
        .replace("./api", "@commonfabric/pattern-language")
        .replace(
            "count:s.items.length",
            "count:s.items.length,also:s.items.length",
        );
    fs::write(s.dir.path().join("main.tsx"), updated).unwrap();
    let upgraded = s.ok(&[
        "save",
        &source,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    assert_ne!(upgraded["plan_hash"], saved["plan_hash"]);
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    for _ in 0..2 {
        s.ok(&["wake-followers", &source, lineage]);
    }
    let follows = s.run(2, &["follows", space], 0);
    assert_eq!(
        field(&follows, "17"),
        "current",
        "{}",
        field(&follows, "24")
    );
    assert_eq!(field(&follows, "16").as_array().unwrap().len(), 1);
    assert!(field(&follows, "2").is_null());
    for instance in instances.iter() {
        assert_eq!(
            s.run(2, &["describe", instance], 0)["plan_hash"],
            upgraded["plan_hash"]
        );
    }
    let view = format!("{app}/also");
    assert_eq!(scalar(&s.run(2, &["read", &view], 0)), &json!(1.0));
    s.run(2, &["call", &format!("{app}/add"), &args], 0);
    assert_eq!(scalar(&s.run(2, &["read", &view], 0)), &json!(2.0));
    fs::write(
        s.dir.path().join("main.tsx"),
        MAIN.replace("./api", "@commonfabric/pattern-language"),
    )
    .unwrap();
    fs::write(
        s.dir.path().join("present.lock"),
        upgraded["lock"].as_str().unwrap(),
    )
    .unwrap();
    let revert = [
        "save",
        space,
        "main.tsx",
        "--lock",
        "present.lock",
        "--update-lock",
        "--revision",
        "2",
    ];
    assert_eq!(s.run(2, &revert, 26)["class"], "guard");
    s.run(2, &["unfollow", space, lineage], 0);
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 0);
    assert_eq!(s.run(2, &revert, 0)["revision"], 3);
    assert_eq!(
        scalar(&s.run(2, &["read", &format!("{app}/count")], 0)),
        &json!(2.0)
    );
}

#[test]
fn t_follow_13_restore_replays_reviewed_release_from_the_monotone_journal() {
    let secret = hex::encode([91u8; 32]);
    let (origin, address) = Server::configured_peer(8, 9, &secret);
    let (source, saved) = release_fixture(&origin);
    let lineage = saved["lineage"].as_str().unwrap();
    let source_id = source.rsplit('/').next().unwrap();
    let mut s = Server::configured(
        9,
        json!({"operators":[did(1)],"peers":[{"connect":address,"server":did(8),"secret":secret,"sources":[source_id]}]}),
    );
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "review",
        "--hold-ms",
        "0",
    ]);
    origin.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    s.ok(&["apply", space, lineage, "1"]);
    let app = s.ok(&["instantiate", space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let host = s.origin.replace("ws://", "cf://");
    append_item(&s, &app, "before backup");
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    let database = s.database(space);
    let backup = ["", "-wal"].map(|suffix| {
        let path = PathBuf::from(format!("{}{suffix}", database.display()));
        let bytes = fs::read(&path).ok();
        (path, bytes)
    });
    let mut s = Server::launch(s.dir, 9);
    let local = |s: &Server, address: &str| {
        format!(
            "cf://{}/{}",
            s.origin.strip_prefix("ws://").unwrap(),
            address.rsplit('/').next().unwrap()
        )
    };
    let space = local(&s, space);
    let updated = MAIN
        .replace("./api", "@commonfabric/pattern-language")
        .replace(
            "{title:string}[]",
            "{title:string;priority:Default<number,1>}[]",
        )
        .replace(
            "count:s.items.length",
            "count:s.items.length,also:s.items.length",
        );
    fs::write(origin.dir.path().join("main.tsx"), updated).unwrap();
    let second = origin.ok(&[
        "save",
        &source,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    assert_ne!(saved["plan_hash"], second["plan_hash"]);
    origin.ok(&["publish", &source, lineage, "--base", "1"]);
    s.ok(&["apply", &space, lineage, "2"]);
    // A second publication of the same executable still has its own record.
    origin.ok(&["publish", &source, lineage, "--base", "2"]);
    s.ok(&["apply", &space, lineage, "3"]);
    let upgrade = field(&s.ok(&["follows", &space]), "16");
    assert_eq!(upgrade.as_array().unwrap().len(), 3);
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    drop(origin);
    let _ = fs::remove_file(format!("{}-shm", database.display()));
    for (path, bytes) in backup {
        match bytes {
            Some(data) => fs::write(path, data).unwrap(),
            None => {
                let _ = fs::remove_file(path);
            }
        }
    }
    let s = Server::launch(s.dir, 9);
    let space = local(&s, &space);
    assert_eq!(
        s.run(1, &["wake-followers", &source, lineage], 15)["states"],
        json!({"unavailable":1})
    );
    assert_eq!(field(&s.ok(&["follows", &space]), "16"), upgrade);
    assert_eq!(
        field(&s.ok(&["read", &format!("{space}/~space/lineages")]), "2"),
        second["plan_hash"]
    );
    assert_eq!(
        field(&s.ok(&["read", &format!("{space}/~space/lineages")]), "3"),
        3
    );
    assert_eq!(field(&s.ok(&["follows", &space]), "17"), "unavailable");
    let app = app.replace(&host, &s.origin.replace("ws://", "cf://"));
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{app}/also")])),
        &json!(1.0)
    );
    append_item(&s, &app, "offline");
    assert_eq!(
        scalar(&s.ok(&["read", &format!("{app}/also")])),
        &json!(2.0)
    );
}

/// In the backup, a reader is bound to the instance of a followed pattern. It
/// was bound to another one before the owner applied a release that removes an
/// export, which the reader of the backup needs. An earlier release changes
/// the order of a list that it reads, which no reader refuses.
#[test]
fn t_follow_13_restore_installs_a_release_that_a_reader_in_the_backup_would_refuse() {
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let source = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    let list = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({
    add:append(s),
    titles:s.items.toSorted((a,b)=>a.title<b.title?-1:1).map(i=>i.title),
    count:s.items.length
}));
"#;
    let reversed = list.replace("a.title<b.title", "a.title>b.title");
    let shorter = reversed.replace("count:s.items.length", "");
    fs::write(s.dir.path().join("main.tsx"), list).unwrap();
    let first = s.ok(&["save", &source, "main.tsx", "--first"]);
    fs::write(s.dir.path().join("lock"), first["lock"].as_str().unwrap()).unwrap();
    let lineage = first["lineage"].as_str().unwrap();
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    let publisher = did(1);
    s.ok(&[
        "follow",
        &space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &publisher,
        "--mode",
        "review",
        "--hold-ms",
        "0",
    ]);
    s.ok(&["apply", &space, lineage, "1"]);
    let app = s.ok(&["instantiate", &space, lineage]);
    let app = app["instance"].as_str().unwrap();
    append_item(&s, app, "a");
    append_item(&s, app, "b");
    fs::write(
        s.dir.path().join("reader.ts"),
        r#"import {pattern,type PatternState,type InstanceRef} from '@commonfabric/pattern-language';
type List = {titles:string[]; count:number};
export const Reader = pattern((s:PatternState<{list:InstanceRef<List>}>)=>({
    shown:s.list.titles.map(t=>t), size:s.list.count
}));
"#,
    )
    .unwrap();
    let saved = s.ok(&["save", &space, "reader.ts", "--first"]);
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let input = lock["exports"]["active"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(key, _)| key.starts_with("input:") && key.ends_with(".list"))
        .unwrap()
        .1
        .to_string();
    let reader = s.ok(&[
        "instantiate",
        &space,
        saved["lineage"].as_str().unwrap(),
        "--bindings",
        &json!({input.as_str():app}).to_string(),
    ]);
    let reader = reader["instance"].as_str().unwrap();
    let read = |s: &Server, app: &str, name: &str| s.ok(&["read", &format!("{app}/{name}")]);
    assert_eq!(scalar(&read(&s, reader, "shown")), &json!(["a", "b"]));
    assert_eq!(scalar(&read(&s, reader, "size")), &json!(2.0));

    let database = s.database(&space);
    let files = ["", "-wal"].map(|suffix| PathBuf::from(format!("{}{suffix}", database.display())));
    let stop = |mut s: Server| {
        s._process.0.kill().unwrap();
        s._process.0.wait().unwrap();
        s.dir
    };
    let host = s.origin.replace("ws://", "cf://");
    let dir = stop(s);
    let backup = files.clone().map(|path| fs::read(path).ok());
    let s = Server::launch(dir, 9);
    let local = |s: &Server, a: &str| a.replace(&host, &s.origin.replace("ws://", "cf://"));
    let (origin, home) = (local(&s, &source), local(&s, &space));
    let release = |text: &str, revision: &str| {
        fs::write(s.dir.path().join("main.tsx"), text).unwrap();
        let saved = s.ok(&[
            "save",
            &origin,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--revision",
            revision,
        ]);
        s.ok(&["publish", &origin, lineage, "--base", revision]);
        saved
    };
    release(&reversed, "1");
    s.ok(&["apply", &home, lineage, "2"]);
    let last = release(&shorter, "2");
    let refused = s.run(1, &["apply", &home, lineage, "3"], 26);
    assert_eq!(refused["class"], "guard");
    // The reader turns to an instance of another pattern, which stays the same.
    fs::write(
        s.dir.path().join("other.tsx"),
        list.replace("const List", "const Other"),
    )
    .unwrap();
    let other = s.ok(&["save", &home, "other.tsx", "--first"]);
    let other = s.ok(&["instantiate", &home, other["lineage"].as_str().unwrap()]);
    let quoted = other["instance"].to_string();
    s.ok(&["bind", &home, &local(&s, reader), &input, &quoted]);
    s.ok(&["apply", &home, lineage, "3"]);

    let dir = stop(s);
    let _ = fs::remove_file(format!("{}-shm", database.display()));
    for (path, bytes) in files.iter().zip(backup) {
        match bytes {
            Some(data) => fs::write(path, data).unwrap(),
            None => drop(fs::remove_file(path)),
        }
    }
    let s = Server::launch(dir, 9);
    let (origin, home) = (local(&s, &source), local(&s, &space));
    s.ok(&["wake-followers", &origin, lineage]);
    let lineages = s.ok(&["read", &format!("{home}/~space/lineages")]);
    let edits = lineages["edits"].as_array().unwrap().iter();
    let mut saved = edits.filter_map(|edit| edit["fields"].as_object());
    let running = saved.find(|fields| fields.values().any(|v| v == lineage));
    let running = running.unwrap();
    assert_eq!(running["2"], last["plan_hash"]);
    assert_eq!(running["3"], 3);
    let app = local(&s, app);
    append_item(&s, &app, "c");
    let titles = s.ok(&["read", &format!("{app}/titles")]);
    assert_eq!(column(&titles), ["c", "b", "a"]);
}

#[test]
fn t_ident_15_delegated_owner_may_follow_apply_and_unfollow() {
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    let follower = s.ok(&["create"]);
    let space = follower["address"].as_str().unwrap();
    let home = s.ok(&["create", "--home"]);
    s.ok(&[
        "delegation",
        "issue",
        home["address"].as_str().unwrap(),
        &did(2),
        "--acts-for",
        "--expires",
        &(now() + 30000).to_string(),
        "--out",
        "link",
    ]);
    // The agent can deliver the publisher's statement. It cannot repeat
    // a release or use that statement for a different verb.
    let statement = field(&s.ok(&["releases", &source, lineage]), "1");
    for verb in ["publish", "retract", "deprecate", "hand-over"] {
        let refusal = s.run(
            2,
            &[
                "call",
                &format!("{source}/~space/{verb}"),
                &json!({"statement":statement}).to_string(),
                "--delegation",
                "link",
            ],
            26,
        );
        assert_eq!(refusal["class"], "guard");
    }
    s.run(
        2,
        &["save", space, "main.tsx", "--first", "--delegation", "link"],
        0,
    );
    let scoped = |args: &[&str], name: &str, role: &str, status| {
        let scope =
            json!({"role":role, "verbs":[[hex::encode(b"commonfabric-space-instance-v001"),name]]})
                .to_string();
        s.run(
            2,
            &[args, &["--delegation", "link", "--scope", &scope]].concat(),
            status,
        );
    };
    let publisher = did(1);
    let args = [
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &publisher,
        "--mode",
        "review",
        "--hold-ms",
        "0",
    ];
    scoped(&args, "apply", "owner", 4);
    scoped(&args, "follow", "writer", 4);
    scoped(&args, "follow", "owner", 0);
    assert_eq!(
        field(&s.ok(&["follows", space]), "14"),
        hex::encode(SigningKey::from_seed(&[2; 32]).did().digest())
    );
    assert_eq!(
        s.run(1, &["wake-followers", &source, lineage], 15)["states"],
        json!({"staged":1})
    );
    scoped(&["apply", space, lineage, "1"], "apply", "owner", 0);
    assert_eq!(field(&s.ok(&["follows", space]), "17"), "current");
    scoped(&["unfollow", space, lineage], "unfollow", "owner", 0);
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 0);
}

/// A first release must provision writable storage without a local save.
/// The successor adds a required field to every existing row.
#[test]
fn t_follow_5_10_13_fresh_rows_and_schema_cutover_survive_restart() {
    let mut s = Server::configured(9, json!({"operators":[did(1)]}));
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        &source,
        "--publisher",
        &did(1),
        "--mode",
        "auto",
        "--hold-ms",
        "0",
    ]);
    s.ok(&["wake-followers", &source, lineage]);
    let mut instances = vec![];
    for i in 1..=3 {
        let app = s.ok(&["instantiate", space, lineage])["instance"]
            .as_str()
            .unwrap()
            .to_string();
        for _ in 0..i {
            append_item(&s, &app, "first");
        }
        instances.push(app);
    }
    let updated = MAIN
        .replace("./api", "@commonfabric/pattern-language")
        .replace(
            "{title:string}[]",
            "{title:string;priority:Default<number,1>}[]",
        )
        .replace(
            "count:s.items.length",
            "count:s.items.length,also:s.items.length",
        );
    fs::write(s.dir.path().join("main.tsx"), updated).unwrap();
    let next = s.ok(&[
        "save",
        &source,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    assert_ne!(next["plan_hash"], saved["plan_hash"]);
    s.ok(&["publish", &source, lineage, "--base", "1"]);
    s.ok(&["wake-followers", &source, lineage]);
    let view = s.ok(&["follows", space]);
    assert_eq!(field(&view, "17"), "current", "{view}");
    assert_eq!(field(&view, "16").as_array().unwrap().len(), 2);
    for (i, app) in instances.iter().enumerate() {
        assert_eq!(s.ok(&["describe", app])["plan_hash"], next["plan_hash"]);
        assert_eq!(
            scalar(&s.ok(&["read", &format!("{app}/also")])),
            &json!((i + 1) as f64)
        );
        append_item(&s, app, "second");
    }
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    let host = s.origin.replace("ws://", "cf://");
    let s = Server::launch(s.dir, 9);
    for (i, app) in instances.iter().enumerate() {
        let app = app.replace(&host, &s.origin.replace("ws://", "cf://"));
        assert_eq!(s.ok(&["describe", &app])["plan_hash"], next["plan_hash"]);
        assert_eq!(
            scalar(&s.ok(&["read", &format!("{app}/count")])),
            &json!((i + 2) as f64)
        );
        append_item(&s, &app, "third");
    }
    let local = |a: &str| a.replace(&host, &s.origin.replace("ws://", "cf://"));
    let space = local(space);
    fs::write(
        s.dir.path().join("main.tsx"),
        MAIN.replace("./api", "@commonfabric/pattern-language"),
    )
    .unwrap();
    fs::write(
        s.dir.path().join("present.lock"),
        next["lock"].as_str().unwrap(),
    )
    .unwrap();
    let revert = [
        "save",
        &space,
        "main.tsx",
        "--lock",
        "present.lock",
        "--update-lock",
        "--revision",
        "2",
    ];
    assert_eq!(s.run(1, &revert, 26)["class"], "guard");
    s.ok(&["unfollow", &space, lineage]);
    assert_eq!(s.ok(&revert)["revision"], 3);
    for (i, app) in instances.iter().enumerate() {
        assert_eq!(
            scalar(&s.ok(&["read", &format!("{}/count", local(app))])),
            &json!((i + 3) as f64)
        );
        append_item(&s, &local(app), "fourth");
    }
}

#[test]
fn t_follow_4_scoped_standing_follow_backfills_registered_reference_only() {
    use commonfabric_core_store::{binding::Store, instances::PatternReference};
    let mut s = Server::configured(9, json!({"operators":[did(1)]}));
    let (source, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    s.ok(&["save", space, "main.tsx", "--lock", "lock", "--first"]);
    s.ok(&["publish", &source, lineage, "--audience", "everyone"]);
    let digest = |name: &str| {
        name.rsplit('/')
            .next()
            .unwrap()
            .parse::<commonfabric_core_identity::MlDsa65Did>()
            .unwrap()
            .digest()
    };
    let selector = json!({"sourceSpace":hex::encode(digest(&source)),
        "publisher":hex::encode(digest(&did(1))),"mode":0,"holdMs":"0000000000000000","keepsSource":false});
    let call = format!("{space}/~space/follow");
    s.ok(&["call", &call, &selector.to_string()]);
    let view = s.ok(&["follows", space]);
    assert_eq!(view["rows"].as_array().unwrap().len(), 1);
    assert_eq!(field(&view, "5"), selector["sourceSpace"]);
    assert_eq!(field(&view, "6"), selector["publisher"]);
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 0);
    s.ok(&["unfollow", space, "--standing"]);
    // Model the DATA-72 registration at the store boundary. The directory
    // has no client verb that accepts a foreign pattern reference.
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    {
        let mut store = Store::open(s.database(space)).unwrap();
        let reference = PatternReference {
            home: digest(&source),
            hash: hex::decode(saved["plan_hash"].as_str().unwrap())
                .unwrap()
                .try_into()
                .unwrap(),
            lineage: hex::decode(lineage).unwrap().try_into().unwrap(),
            inputs: Default::default(),
        };
        store.write(|w| w.register_pattern(&reference)).unwrap();
    }
    let host = s.origin.replace("ws://", "cf://");
    let s = Server::launch(s.dir, 9);
    let local = |a: &str| a.replace(&host, &s.origin.replace("ws://", "cf://"));
    s.ok(&["call", &local(&call), &selector.to_string()]);
    assert_eq!(
        s.ok(&["wake-followers", &local(&source), lineage])["woken"],
        1
    );
    s.ok(&["unfollow", &local(space), lineage]);
    assert_eq!(
        s.ok(&["wake-followers", &local(&source), lineage])["woken"],
        0
    );
    s.ok(&["unfollow", &local(space), "--standing"]);
}

const BOUNDED: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string,rank:number}[],[]>};
const fill = handler<{titles:string[]},State>(({titles},s)=>{
  for (const title of titles) s.items.push({title,rank:titles.length});
});
const spread = handler<{copies:number[],titles:string[]},State>(({copies,titles},s)=>{
  for (const copy of copies) {
    for (const title of titles) s.items.push({title,rank:copy});
  }
});
export const List = pattern((s:PatternState<State>)=>({
  fill:fill(s),
  spread:spread(s),
  count:s.items.length,
  ranked:s.items.toSorted((a,b)=>a.rank-b.rank),
  selected:s.items.filter((item)=>item.rank>0),
  compound:{titles:s.items.map((item)=>item.title)},
}));
"#;

/// `count` titles of `length` characters, as the argument record of `fill`.
fn titles(count: usize, length: usize) -> Value {
    json!({"0": vec!["t".repeat(length); count]})
}

/// Calls a verb through the client library, which takes arguments of any
/// size. Returns the reply, which for a refusal is what the client reports.
fn call(s: &Server, address: &str, arguments: Value) -> Value {
    use commonfabric_core_client::{Client, Credentials, Failure, Journal, random};
    let credentials = std::sync::Arc::new(Credentials {
        signer: SigningKey::from_seed(&[1; 32]),
        chain: vec![],
        scope: None,
        deployment: Some(s.deployment.parse().unwrap()),
    });
    let journal = Journal(s.dir.path().join("journal"));
    let address = parse_lenient(address, None).unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let mut client = Client::connect(&s.origin, credentials, journal, None)
            .await
            .unwrap();
        client
            .call(&address, arguments, random().unwrap(), &mut |_| Ok(false))
            .await
            .unwrap_or_else(|error| error.downcast::<Failure>().unwrap().0)
    })
}

#[test]
fn t_call_8_t_read_4_a_reached_bound_is_stated_and_the_space_stays_usable() {
    let s = Server::start();
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    fs::write(s.dir.path().join("main.tsx"), BOUNDED).unwrap();
    let saved = s.ok(&["save", &space, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let app = s.ok(&["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let fill = format!("{app}/fill");
    let count = || {
        scalar(&s.ok(&["read", &format!("{app}/count")]))
            .as_f64()
            .unwrap()
    };
    let bound = |limit: &str, value: u64| json!({"Limit": {"limit": limit, "value": value}});

    // Text crosses the interface as UTF-16, so this event is over 9 MiB.
    let rejected = call(&s, &fill, titles(2_000, 2_500));
    assert_eq!(rejected["status"], "rejected");
    assert_eq!(rejected["class"], "budget");
    assert_eq!(rejected["detail"], bound("event-bytes", 9 << 20));
    assert_eq!(count(), 0.0);

    // This event is within the bound. Its handler writes each title many
    // times, which the event's bytes do not pay for (CORE-111).
    let arguments = json!({
        "0": (0..16).collect::<Vec<_>>(),
        "1": vec!["t".repeat(1_000); 2_000],
    });
    let refused = call(&s, &format!("{app}/spread"), arguments);
    assert_eq!(refused["status"], "refused");
    assert_eq!(refused["detail"], bound("fuel", 1_000_000));
    assert_eq!(count(), 0.0);
    let recorded = s.run(
        1,
        &["outcome", refused["client_event_id"].as_str().unwrap()],
        28,
    );
    assert_eq!(recorded["detail"], refused["detail"]);

    for _ in 0..9 {
        assert_eq!(call(&s, &fill, titles(500, 8))["status"], "committed");
    }
    assert_eq!(count(), 4_500.0);
    for export in ["ranked", "selected"] {
        let address = format!("{app}/{export}");
        let first = s.ok(&["read", &address, "--count", "4100"]);
        let rows = first["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 4100);
        let last = parse_lenient(rows[4099].as_str().unwrap(), None).unwrap();
        let Some(commonfabric_core_client::Entity::Row(id)) = last.entity() else {
            panic!()
        };
        let page = s.ok(&[
            "read",
            &address,
            "--count",
            "500",
            "--after",
            &hex::encode(id),
        ]);
        let rest = page["rows"].as_array().unwrap();
        assert_eq!(rest.len(), 400);
        let ids = rows
            .iter()
            .chain(rest)
            .map(|v| v.as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), 4500);
    }
    let read = s.run(1, &["read", &format!("{app}/compound")], 28);
    assert_eq!(read["detail"], bound("elements", 4_096));
    assert_eq!(count(), 4_500.0);

    // Keep the subscription open across a write that sorts ahead of the
    // entire first page, including the rows past the array bound.
    use commonfabric_core_client::{Client, Credentials, Journal, Read};
    let credentials = std::sync::Arc::new(Credentials {
        signer: SigningKey::from_seed(&[1; 32]),
        chain: vec![],
        scope: None,
        deployment: Some(s.deployment.parse().unwrap()),
    });
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let client = Client::connect(
            &s.origin,
            credentials,
            Journal(s.dir.path().join("follow")),
            None,
        )
        .await
        .unwrap();
        let ranked = parse_lenient(&format!("{app}/ranked"), None).unwrap();
        let mut first = true;
        let subscription = client.follow(
            &ranked,
            Read {
                count: Some(4100),
                ..Default::default()
            },
            |image| {
                if first {
                    first = false;
                    assert_eq!(image["status"], "first");
                    assert_eq!(image["rows"].as_array().unwrap().len(), 4100);
                    s.ok(&["call", &fill, &titles(1, 3).to_string()]);
                    Ok(())
                } else {
                    assert_eq!(image["status"], "delta");
                    assert!(image["edits"].as_array().unwrap().iter().any(|edit| {
                        edit["op"] == "update"
                            && edit["fields"]
                                .as_object()
                                .unwrap()
                                .values()
                                .any(|v| v == "ttt")
                    }));
                    Err("received update".into())
                }
            },
        );
        let result = tokio::time::timeout(std::time::Duration::from_secs(120), subscription)
            .await
            .unwrap();
        assert_eq!(result.unwrap_err().to_string(), "received update");
    });
    assert_eq!(count(), 4501.0);
}

const APART: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>,note:Default<string,''>};
const fill = handler<{titles:string[]},Pick<State,'items'>>(({titles},s)=>{
  for (const title of titles) s.items.push({title});
});
const rename = handler<{note:string},Pick<State,'note'>>(({note},s)=>{s.note = note;});
export const List = pattern((s:PatternState<State>)=>({
  fill:fill(s),
  rename:rename(s),
  count:s.items.length,
  note:s.note,
}));
"#;

/// The work log's lines for requests of one kind among the requests `step`
/// made. The counts in a line are the store binding's own.
fn work(s: &Server, kind: &str, step: impl FnOnce()) -> Vec<Value> {
    let log = s.dir.path().join("work.jsonl");
    let lines = || fs::read_to_string(&log).unwrap_or_default();
    let before = lines().lines().count();
    step();
    lines()
        .lines()
        .skip(before)
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["request"] == kind)
        .collect()
}

/// Waits until the work log has the line of every event that the space of
/// `instance` has answered. The server writes that line when the event's turn
/// ends, which can be after the answer. A read takes a later turn.
fn logged(s: &Server, instance: &str) {
    let (space, _) = instance.rsplit_once('/').unwrap();
    s.ok(&["read", &format!("{space}/~space/lineages")]);
}

/// The rows the space's reader read for requests of one kind among the
/// requests `step` made.
fn rows_read(s: &Server, kind: &str, step: impl FnOnce()) -> u64 {
    work(s, kind, step)
        .iter()
        .map(|record| record["rows_read"].as_u64().unwrap())
        .sum()
}

#[test]
fn a_request_reads_only_the_relations_it_names() {
    let mut s = Server::counting_loads();
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    fs::write(s.dir.path().join("main.tsx"), APART).unwrap();
    let saved = s.ok(&["save", &space, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let mut app = s.ok(&["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = |s: &Server, app: &str, name: &str| {
        scalar(&s.ok(&["read", &format!("{app}/{name}")])).clone()
    };
    let rename = |s: &Server, app: &str, note: &str| {
        let reply = call(s, &format!("{app}/rename"), json!({"0": note}));
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    // The first write of the scalar creates its row, which every later
    // request reads.
    rename(&s, &app, "before");
    let mut measured = vec![];
    for size in [500, 3_000] {
        while (read(&s, &app, "count").as_f64().unwrap() as usize) < size {
            let reply = call(&s, &format!("{app}/fill"), titles(500, 8));
            assert_eq!(reply["status"], "committed", "{reply}");
        }
        // Restart so the in-memory engine starts cold and the first read of
        // `count` must load `items` from SQLite while scalar reads/events do not.
        let old_origin = s.origin.clone();
        s._process.0.kill().unwrap();
        s._process.0.wait().unwrap();
        let dir = s.dir;
        s = Server::try_launch_with(dir, 9, "in-process", Some(false)).unwrap();
        app = app.replace(
            &old_origin.replace("ws://", "cf://"),
            &s.origin.replace("ws://", "cf://"),
        );
        let note = format!("at {size}");
        let event = rows_read(&s, "event", || {
            rename(&s, &app, &note);
            logged(&s, &app);
        });
        let mut value = Value::Null;
        let scalar = rows_read(&s, "subscribe", || value = read(&s, &app, "note"));
        assert_eq!(value, json!(note));
        let mut count = Value::Null;
        let collection = rows_read(&s, "subscribe", || count = read(&s, &app, "count"));
        assert_eq!(count.as_f64().unwrap() as usize, size);
        measured.push((scalar, event, collection));
    }
    let [small, large] = measured[..] else {
        unreachable!()
    };
    assert_eq!(
        (small.0, small.1),
        (large.0, large.1),
        "rows read for (the scalar's read, the scalar's event) at 500 and at 3,000 rows"
    );
    // The counter does see the collection: a cold read that names it loads it.
    assert!(large.2 >= small.2 + 2_500, "{small:?} {large:?}");
}

const NEWEST: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type Item = {at:number,key:string};
type State = {items:Default<Item[],[]>};
const fill = handler<{rows:Item[]},State>(({rows},s)=>{
  for (const row of rows) s.items.push({at:row.at,key:row.key});
});
const move = handler<{at:number,key:string},State>(({at,key},s)=>{
  const stored = s.items.find((item)=>item.key === key);
  if (stored !== undefined) stored.at = at;
});
export const List = pattern((s:PatternState<State>)=>({
  fill:fill(s),
  move:move(s),
  count:s.items.length,
  newest:s.items.toSorted((a,b)=>b.at-a.at).slice(0,5),
  newestKeys:s.items.toSorted((a,b)=>b.at-a.at).slice(0,5).map((item)=>item.key),
}));
"#;

/// The one field of each row of a view, in the order of its rows.
fn column(reply: &Value) -> Vec<Value> {
    let edits = reply["edits"].as_array().unwrap();
    reply["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|address| {
            let edit = edits
                .iter()
                .find(|e| e["op"] == "update" && e["address"] == *address)
                .unwrap();
            let fields = edit["fields"].as_object().unwrap();
            assert_eq!(fields.len(), 1);
            fields.values().next().unwrap().clone()
        })
        .collect()
}

/// Writes 500 and then 3,000 rows to `NEWEST`, moves rows to the front and
/// back, and reads the window of the newest five after each step. Checks the
/// window's length, and the order the whole relation gives, which
/// `newestKeys` computes from every row. Returns, for each size, the rows
/// read, rows decoded, and pages read for the last read of the window.
fn newest_window(s: &Server) -> Vec<(u64, u64, u64)> {
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    fs::write(s.dir.path().join("main.tsx"), NEWEST).unwrap();
    let saved = s.ok(&["save", &space, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let app = s.ok(&["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let committed = |verb: &str, arguments: Value| {
        let reply = call(s, &format!("{app}/{verb}"), arguments);
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    // Rows `from..to`, each with its ordinal as its time, so the newest is
    // the last written.
    let fill = |from: usize, to: usize| {
        let rows = (from..to)
            .map(|n| json!({"0": n, "1": format!("k{n}")}))
            .collect::<Vec<_>>();
        committed("fill", json!({"0": rows}));
    };
    let newest = || {
        let reply = s.ok(&["read", &format!("{app}/newest")]);
        assert_eq!(reply["rows"].as_array().map(Vec::len), Some(5), "{reply}");
        reply
    };
    let expect = |ordinals: &[usize]| {
        let bare = newest();
        let rows = bare["rows"].as_array().unwrap();
        for (address, n) in rows.iter().zip(ordinals) {
            let edit = bare["edits"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["op"] == "update" && e["address"] == *address)
                .unwrap();
            let fields = edit["fields"].as_object().unwrap();
            assert_eq!(fields.len(), 2);
            assert!(
                fields.values().any(|v| *v == json!(format!("k{n}"))),
                "{fields:?}"
            );
            let latest = *ordinals.iter().max().unwrap();
            let at = if *n == 3 || *n == 7 {
                1_000_001 + latest
            } else {
                *n
            };
            assert!(
                fields.values().any(|v| v.as_f64() == Some(at as f64)),
                "{fields:?}"
            );
        }
        let keys = ordinals
            .iter()
            .map(|n| json!(format!("k{n}")))
            .collect::<Vec<_>>();
        let read = s.ok(&["read", &format!("{app}/newestKeys")]);
        assert_eq!(column(&read), keys, "{read}");
    };
    let mut measured = vec![];
    for (from, size) in [(0, 500), (500, 3_000)] {
        for start in (from..size).step_by(500) {
            fill(start, start + 500);
        }
        let last = size - 1;
        expect(&[last, last - 1, last - 2, last - 3, last - 4]);
        // An update that reorders: an old row becomes the newest, and a
        // second one ties with it and follows it, in the collection's order.
        committed("move", json!({"0": 1_000_000 + size, "1": "k7"}));
        expect(&[7, last, last - 1, last - 2, last - 3]);
        committed("move", json!({"0": 1_000_000 + size, "1": "k3"}));
        expect(&[3, 7, last, last - 1, last - 2]);
        // Both go back, so the next size starts from the written order.
        committed("move", json!({"0": 3, "1": "k3"}));
        committed("move", json!({"0": 7, "1": "k7"}));
        expect(&[last, last - 1, last - 2, last - 3, last - 4]);
        let lines = work(s, "subscribe", || {
            newest();
        });
        let sum = |count: &str| -> u64 { lines.iter().map(|l| l[count].as_u64().unwrap()).sum() };
        measured.push((sum("rows_read"), sum("rows_decoded"), sum("pages_read")));
    }
    measured
}

/// A window of the newest rows is answered from the store's index
/// (STORE-38): it reads the same rows and pages whatever the collection
/// holds (T-STORE-9).
#[test]
fn a_window_of_the_newest_rows_reads_the_same_at_any_store_size() {
    let measured = newest_window(&Server::counting_loads());
    let [small, large] = measured[..] else {
        unreachable!()
    };
    assert_eq!(
        (small.0, small.1),
        (large.0, large.1),
        "(rows read, rows decoded) for a window of five at 500 and at 3,000 rows"
    );
    // An index six times as large can be one level deeper.
    assert!(
        large.2 <= small.2 + 4,
        "pages read for a window of five: {} at 500 rows, {} at 3,000",
        small.2,
        large.2
    );
}

/// The window read from the index gives the rows, in the order, that the
/// whole relation gives: the server computes each read again from every
/// relation and ends on a difference.
#[test]
fn a_window_of_the_newest_rows_answers_as_the_whole_relation() {
    newest_window(&Server::checking_loads());
}

/// Installs `NEWEST` in a new space and returns the instance's address and
/// what the save replied.
fn install_newest(s: &Server, source: &str) -> (String, String, Value) {
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    fs::write(s.dir.path().join("main.tsx"), source).unwrap();
    let saved = s.ok(&["save", &space, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let app = s.ok(&["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    (space, app, saved)
}

#[test]
fn named_batches_round_trip_and_keep_the_numeric_form_for_scripts() {
    let s = Server::start();
    let source = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type Status = "open" | "closed";
type Item = {title:string; status:Status};
type State = {items:Default<Item[],[]>};
const publish = handler<{rows:Item[]},State>(({rows},s)=>{
  for(const item of rows) s.items.push({title:item.title,status:item.status});
});
export const Store=pattern((s:PatternState<State>)=>{
    const rows=s.items.map(item=>({status:item.status,title:item.title}));
    return {publish:publish(s),rows};
});"#;
    let (_, app, _) = install_newest(&s, source);
    let publish = format!("{app}/publish");
    let rows = format!("{app}/rows");
    let missing = format!("{app}/missing");
    for named in [false, true] {
        let mut invalid = vec!["follow", &rows, "--count", "0"];
        let mut unknown = vec!["follow", &missing];
        if named {
            invalid.push("--named");
            unknown.push("--named");
        }
        s.run(1, &invalid, 2);
        s.run(1, &unknown, 11);
    }
    let batch = json!({"rows":[{"title":"First","status":"open"}]});
    assert_eq!(call(&s, &publish, batch.clone())["status"], "committed");
    let fields = |named: bool| {
        let mut args = vec!["read", &rows];
        if named {
            args.push("--named");
        }
        let result = s.ok(&args);
        result["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == "update")
            .unwrap()["fields"]
            .clone()
    };
    let first = fields(true);
    assert_eq!(first, batch);
    let numeric = fields(false);
    assert_eq!(
        numeric.as_object().unwrap().values().next().unwrap(),
        &json!([{"0":1,"1":"First"}])
    );
    assert_eq!(call(&s, &publish, first)["status"], "committed");
    assert_eq!(
        call(&s, &publish, json!({"rows":[{"0":"closed","1":"Second"}]}))["status"],
        "committed"
    );
    for invalid in [
        json!({"title":"X","status":"open","0":"closed"}),
        json!({"title":"X","status":"open","other":1}),
        json!({"title":"X","status":"unknown"}),
    ] {
        let args = json!({"rows":[invalid]}).to_string();
        assert_eq!(s.run(1, &["call", &publish, &args], 2)["status"], "usage");
    }
    assert_eq!(
        fields(true)["rows"],
        json!([
            {"title":"First","status":"open"},{"title":"First","status":"open"},{"title":"Second","status":"closed"}
        ])
    );
}

#[test]
fn special_numbers_survive_a_call_and_read_after_restart() {
    let s = Server::start();
    let source = NEWEST.replace(
        "count:s.items.length,",
        "numbers:s.items.map(item=>item.at),",
    );
    let (_, app, _) = install_newest(&s, &source);
    let numbers = [
        json!(0.0),
        json!({"/SpecialNumber@1":"-0"}),
        json!({"/SpecialNumber@1":"NaN"}),
        json!({"/SpecialNumber@1":"+Infinity"}),
        json!({"/SpecialNumber@1":"-Infinity"}),
        json!(-7.25),
    ];
    let rows = numbers
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"0":n,"1":i.to_string()}))
        .collect::<Vec<_>>();
    let input = json!({"0":rows}).to_string();
    let receipt = s.ok(&["call", &format!("{app}/fill"), &input]);
    assert_eq!(receipt["status"], "committed");
    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    let app = app.replace(&host, &s.origin.replace("ws://", "cf://"));
    let reply = s.ok(&["read", &format!("{app}/numbers")]);
    assert_eq!(column(&reply), numbers);
}

#[test]
fn a_read_gives_the_rows_beside_a_value_that_failed() {
    let s = Server::start();
    let source = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Note {text:string}
type State = {notes:Default<Note[],[]>};
const add = handler<{text:string},State>(({text},s)=>{ s.notes.push({text}); });
const remove = handler<{note:Note},State>(({note},s)=>{ s.notes.remove(note); });
const parsed = (text:string):string => JSON.parse(text);
export const Notes = pattern((s:PatternState<State>)=>({
  add:add(s),
  remove:remove(s),
  parsed:s.notes.map((note)=>parsed(note.text)),
}));"#;
    let (_, app, saved) = install_newest(&s, source);
    for text in [r#""first""#, "not JSON", r#""third""#] {
        let args = json!({ "text": text }).to_string();
        s.ok(&["call", &format!("{app}/add"), &args]);
    }
    let reply = s.ok(&["read", &format!("{app}/parsed"), "--named"]);
    assert_eq!(
        column(&reply),
        [json!("first"), json!(null), json!("third")]
    );
    let edits = reply["edits"].as_array().unwrap();
    let reasons = edits.iter().filter_map(|edit| edit.get("unavailable"));
    assert_eq!(reasons.collect::<Vec<_>>(), [&json!({"parsed":"error"})]);

    // The server remembers the rows that it sent, so a call may name one of them.
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let row = json!({
        "relation":lock["relations"]["active"]["entry#Notes.notes"],"address":reply["rows"][0]
    });
    let mut session = Session::start(&s, &s.origin, &[]);
    let read = session.ask(json!({"id":1,"op":"read","address":format!("{app}/parsed")}));
    assert_eq!(read["rows"], reply["rows"]);
    let removed = session.ask(json!({
        "id":2,"op":"call","address":format!("{app}/remove"),"event":hex::encode([2; 32]),
        "args":{"note":row}
    }));
    assert_eq!(removed["status"], "committed", "{removed}");
    session.close();
}

#[test]
fn unpaired_surrogates_stay_distinct_from_replacement_characters() {
    let s = Server::start();
    let (_, app, _) = install_newest(&s, NEWEST);
    let keys = [
        json!({"utf16":[0xd800, 0x61, 0xdc00, 0xd83d, 0xde00]}),
        json!("�a�😀"),
    ];
    let rows = keys
        .iter()
        .enumerate()
        .map(|(i, key)| json!({"0":i,"1":key}))
        .collect::<Vec<_>>();
    let input = json!({"0":rows}).to_string();
    let receipt = s.ok(&["call", &format!("{app}/fill"), &input]);
    assert_eq!(receipt["status"], "committed");
    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    let app = app.replace(&host, &s.origin.replace("ws://", "cf://"));
    let reply = s.ok(&["read", &format!("{app}/newestKeys")]);
    assert_eq!(column(&reply), [keys[1].clone(), keys[0].clone()]);
}

/// A client can search, write and replace one subscription on one lease.
/// Check the projected search against an independent full scan.
#[test]
fn session_follows_parameterized_search_through_a_write() {
    let s = Server::checking_loads();
    let source=NEWEST.replace("import {pattern,", "import {searchText,pattern,").replace("  count:s.items.length,", r#"  hits:(text:string)=>searchText(s.items,text,{fields:row=>[row.key],prefix:true}).slice(0,50).map(hit=>hit.row.key),"#);
    let (_, app, _) = install_newest(&s, &source);
    let mut process = Process(
        s.command(1, &["session"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdin = process.0.stdin.take().unwrap();
    let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    let mut receive = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let mut send = |v: Value| writeln!(stdin, "{v}").unwrap();
    let hits = format!("{app}/hits");
    let parameters = "0100000004040000007400720065006500";
    send(json!({"id":1,"op":"follow","address":hits,"parameters":parameters}));
    let first = receive();
    assert_eq!(first["reply"]["status"], "first", "{first}");
    send(
        json!({"id":2,"op":"call","address":format!("{app}/fill"),"event":"71".repeat(32),"args":{"rows":[{"0":1,"1":"trees"},{"0":2,"1":"fruit"}]}}),
    );
    let mut replies = [receive(), receive()];
    replies.sort_by_key(|v| v["id"].as_u64());
    assert_eq!(replies[0]["reply"]["status"], "delta", "{replies:?}");
    assert_eq!(replies[1]["reply"]["status"], "committed");
    send(json!({"id":1,"op":"cancel"}));
    send(json!({"id":3,"op":"read","address":format!("{app}/absent")}));
    let error = receive();
    assert_eq!(error["id"], 3);
    assert_eq!(error["reply"]["status"], "not-found", "{error}");
    send(json!({"id":4,"op":"read","address":hits,"parameters":parameters}));
    let reply = receive();
    assert_eq!(reply["id"], 4);
    assert_eq!(column(&reply["reply"]), vec![json!("trees")]);
    send(
        json!({"id":5,"op":"call","address":format!("{app}/fill"),"event":"72".repeat(32),"args":{"rows":[{"0":3,"1":"treehouse"}]}}),
    );
    writeln!(stdin, "invalid").unwrap();
    drop(stdin);
    let committed = receive();
    assert_eq!(committed["id"], 5);
    assert_eq!(committed["reply"]["status"], "committed", "{committed}");
    assert!(!process.0.wait().unwrap().success());
}

/// A `cf session` process, with its input as a value so that a test can close it.
struct Session {
    process: Process,
    stdin: Option<std::process::ChildStdin>,
    lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
}

impl Session {
    fn start(s: &Server, origin: &str, flags: &[&str]) -> Self {
        let mut process = Process(
            s.command(1, &[&["session"], flags].concat())
                .env("CF_SERVER", origin)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        Self {
            stdin: process.0.stdin.take(),
            lines: BufReader::new(process.0.stdout.take().unwrap()).lines(),
            process,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&mut self) -> Value {
        serde_json::from_str(&self.lines.next().unwrap().unwrap()).unwrap()
    }

    /// Sends one request and returns its reply, with no other work in flight.
    fn ask(&mut self, message: Value) -> Value {
        let id = message["id"].clone();
        self.send(message);
        let line = self.receive();
        assert_eq!(line["id"], id, "{line}");
        assert!(line.get("failed").is_none(), "{line}");
        line["reply"].clone()
    }

    fn fail(&mut self, message: Value) -> Value {
        let id = message["id"].clone();
        self.send(message);
        let line = self.receive();
        assert_eq!(line["id"], id, "{line}");
        assert_eq!(line["failed"], true, "{line}");
        line["reply"].clone()
    }

    fn close(mut self) {
        self.stdin.take();
        assert!(self.process.0.wait().unwrap().success());
    }
}

/// Forwards connections to a server, and refuses or cuts them on request.
struct Relay {
    origin: String,
    open: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Drops what clients send, so that a request is never delivered.
    discarding: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Receives a message for each piece that was dropped.
    discarded: std::sync::mpsc::Receiver<()>,
    streams: std::sync::Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
}

impl Relay {
    /// A server that admits this relay's address as a development origin.
    fn start() -> (Server, Self) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = Server::deployed(9, json!({}));
        let path = dir.path().join("config.json");
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["dev_origins"] = json!([format!("http://{}", listener.local_addr().unwrap())]);
        fs::write(path, config.to_string()).unwrap();
        let s = Server::launch(dir, 9);
        let (report, discarded) = std::sync::mpsc::channel();
        let relay = Self {
            discarded,
            origin: format!("ws://{}", listener.local_addr().unwrap()),
            open: Default::default(),
            discarding: Default::default(),
            streams: Default::default(),
        };
        let target = s.origin.trim_start_matches("ws://").to_owned();
        let (open, streams) = (relay.open.clone(), relay.streams.clone());
        let discarding = relay.discarding.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                let mut kept = streams.lock().unwrap();
                if !open.load(std::sync::atomic::Ordering::SeqCst) {
                    continue;
                }
                let server = std::net::TcpStream::connect(&target).unwrap();
                for (from, to, sent) in [(&client, &server, true), (&server, &client, false)] {
                    let (discarding, report) = (discarding.clone(), report.clone());
                    let (mut from, mut to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
                    std::thread::spawn(move || {
                        let mut bytes = [0; 8192];
                        while let Ok(n @ 1..) = from.read(&mut bytes) {
                            let dropped =
                                sent && discarding.load(std::sync::atomic::Ordering::SeqCst);
                            if dropped {
                                let _ = report.send(());
                            } else if to.write_all(&bytes[..n]).is_err() {
                                break;
                            }
                        }
                        let _ = to.shutdown(std::net::Shutdown::Both);
                    });
                }
                kept.extend([client, server]);
            }
        });
        (s, relay)
    }

    fn admit(&self, open: bool) {
        self.open.store(open, std::sync::atomic::Ordering::SeqCst);
    }

    fn discard(&self, discarding: bool) {
        self.discarding
            .store(discarding, std::sync::atomic::Ordering::SeqCst);
    }

    fn cut(&self) {
        for stream in self.streams.lock().unwrap().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// The same address, reached through this relay.
    fn through(&self, s: &Server, address: &str) -> String {
        address.replace(
            s.origin.trim_start_matches("ws://"),
            self.origin.trim_start_matches("ws://"),
        )
    }
}

#[test]
fn a_session_predicts_the_lock_of_a_save_that_renames_a_field() {
    let s = Server::start();
    let mut session = Session::start(&s, &s.origin, &[]);
    let source = r#"import { type Default, pattern, type PatternState, type PerSpace } from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{ title: PerSpace<Default<string, "">> }>) => ({ shown: s.title }));
"#;
    let created = session.ask(json!({"id":1,"op":"create","event":hex::encode([1; 32])}));
    let first = session.ask(json!({
        "id":2,"op":"save","space":created["address"],"entry":"main.tsx",
        "modules":{"main.tsx":source},"event":hex::encode([2; 32])
    }));
    assert_eq!(first["status"], "committed", "{first}");

    let mut next = json!({
        "id":3,"op":"next_lock","entry":"main.tsx","lock":first["lock"],
        "modules":{"main.tsx":source.replace("title", "heading")}
    });
    let refused = session.fail(next.clone());
    assert_eq!(
        (&refused["status"], &refused["diagnostics"][0]["code"]),
        (&json!("rejected"), &json!("PLAN-11"))
    );

    // Every name in the lock that is made from the field's name moves with it.
    let lock: Value = serde_json::from_str(first["lock"].as_str().unwrap()).unwrap();
    let sections = lock
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(section, value)| {
            let nested = value.as_object().into_iter().flatten();
            std::iter::once((section.clone(), value.clone())).chain(
                nested.map(move |(name, value)| (format!("{section}/{name}"), value.clone())),
            )
        });
    let edits: Vec<_> = sections
        .flat_map(|(section, value)| {
            let names = value["active"].as_object().cloned().unwrap_or_default();
            names.into_iter().filter(|(name, _)| name.contains("title")).map(move |(name, _)| {
                json!({"section":section,"name":name,"rename_to":name.replace("title", "heading")})
            })
        })
        .collect();
    assert!(!edits.is_empty(), "{lock}");
    next["id"] = json!(4);
    next["edits"] = json!(edits);
    let predicted = session.ask(next.clone());
    assert_eq!(predicted["status"], "compiled", "{predicted}");

    // A name without its `rename_to` is not taken for one that is given up.
    next["id"] = json!(5);
    next["edits"] = json!([{"section":"exports","name":"title"}]);
    assert_eq!(session.fail(next.clone())["status"], "usage");
    next["id"] = json!(6);
    next["edits"] = json!([{"section":"exports","name":"title","rename_to":""}]);
    assert_eq!(session.fail(next.clone())["status"], "usage");

    // Only the installed source tells which sites a lock numbers by their order.
    let mut numbered = lock.clone();
    numbered["derivedSites"]["active"]["entry#default/request/0"] = json!(1);
    next["id"] = json!(7);
    next["edits"] = json!([]);
    next["lock"] = json!(numbered.to_string());
    let refused = session.fail(next.clone());
    assert_eq!(refused["status"], "usage", "{refused}");
    assert!(
        refused.to_string().contains("numbered by their order"),
        "{refused}"
    );
    next["lock"] = first["lock"].clone();

    next["id"] = json!(8);
    next["modules"] = json!({"main.tsx":"export const a = 1;\n"});
    assert_eq!(
        session.fail(next.clone())["diagnostics"][0]["code"],
        "PLAN-4"
    );

    let mut save = json!({
        "id":9,"op":"save","space":created["address"],"entry":"main.tsx",
        "modules":{"main.tsx":source.replace("title", "heading")},"lock":first["lock"],
        "revision":1,"update_lock":true,"event":hex::encode([7; 32])
    });
    assert_eq!(session.ask(save.clone())["status"], "rejected");
    save["id"] = json!(10);
    save["edits"] = json!(edits);
    save["event"] = json!(hex::encode([8; 32]));
    save["update_lock"] = json!(false);
    let refused = session.fail(save.clone());
    assert_eq!(
        (&refused["status"], &refused["journaled"]),
        (&json!("usage"), &json!(false))
    );
    save["id"] = json!(11);
    save["update_lock"] = json!(true);
    let saved = session.ask(save);
    assert_eq!(saved["status"], "committed", "{saved}");
    assert_eq!(saved["lock"], predicted["lock"]);
}

#[test]
fn a_session_installs_inspects_and_recovers_events_without_another_command() {
    let s = Server::start();
    fs::write(
        s.dir.path().join("main.tsx"),
        MAIN.replace("./api", "@commonfabric/pattern-language"),
    )
    .unwrap();
    let mut session = Session::start(&s, &s.origin, &[]);
    let event = |n: u8| hex::encode([n; 32]);

    let bundle = session.ask(json!({"id":1,"op":"bundle","entry":s.dir.path().join("main.tsx")}));
    assert_eq!(bundle["status"], "bundled", "{bundle}");
    let created = session.ask(json!({"id":2,"op":"create","event":event(2)}));
    assert_eq!(created["status"], "committed", "{created}");
    let space = &created["address"];
    let mut save = json!({
        "id":3,"op":"save","space":space,"entry":bundle["entry"],"modules":bundle["modules"],
        "check":true
    });
    let checked = session.ask(save.clone());
    assert_eq!(checked["status"], "checked", "{checked}");
    save["id"] = json!(4);
    save["check"] = json!(false);
    save["event"] = json!(event(4));
    let saved = session.ask(save.clone());
    assert_eq!(saved["status"], "committed", "{saved}");
    let lineage = &saved["lineage"];

    // An event ID in use is refused before anything is sent.
    save["id"] = json!(5);
    let used = session.fail(save);
    assert_eq!(
        (&used["journal"], &used["journaled"], &used["event"]),
        (&json!("used"), &json!(true), &json!(event(4)))
    );

    let installed = session.ask(json!({"id":6,"op":"lineage","space":space,"lineage":lineage}));
    assert_eq!(
        installed,
        json!({"status":"installed","plan_hash":saved["plan_hash"],"revision":1})
    );
    let absent = session.ask(json!({"id":7,"op":"lineage","space":space,"lineage":event(9)}));
    assert_eq!(absent["status"], "not-installed");
    let source =
        session.ask(json!({"id":8,"op":"source","space":space,"plan_hash":saved["plan_hash"]}));
    assert_eq!(source["modules"], bundle["modules"]);

    // Only an instance of the lineage that a space was created with can be its root.
    let rooted = session.ask(json!({"id":9,"op":"create","root":lineage,"event":event(9)}));
    let home = rooted["address"].as_str().unwrap();
    fs::write(s.dir.path().join("lock"), saved["lock"].as_str().unwrap()).unwrap();
    s.ok(&["save", home, "main.tsx", "--first", "--lock", "lock"]);
    let instance = s.ok(&["instantiate", home, lineage.as_str().unwrap()])["instance"].clone();
    let designated = session.ask(json!({
        "id":10,"op":"set_root","space":home,"instance":instance,"event":event(8)
    }));
    assert_eq!(designated["status"], "committed", "{designated}");
    let described = session.ask(json!({"id":11,"op":"describe","address":instance}));
    assert_eq!(described["status"], "described");
    let root = session.ask(json!({"id":12,"op":"resolve","address":format!("{home}/~root")}));
    assert_eq!(root["address"], instance);

    let count = format!("{}/count", instance.as_str().unwrap());
    let plain = session.ask(json!({"id":13,"op":"read","address":count}));
    let labeled =
        session.ask(json!({"id":14,"op":"read","address":count,"labeled":true,"compact":true}));
    assert!(plain["projection"].is_string() && labeled.get("projection").is_none());
    let update = |reply: &Value| {
        reply["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|edit| edit["op"] == "update")
            .unwrap()
            .clone()
    };
    assert_eq!(update(&plain)["fields"], update(&labeled)["fields"]);
    assert!(update(&labeled)["field_labels"].is_object());
    assert!(update(&plain).get("field_labels").is_none());
    let both =
        session.fail(json!({"id":15,"op":"read","address":count,"labeled":true,"named":true}));
    assert_eq!(both["status"], "usage");

    let replayed = session.ask(json!({"id":16,"op":"replay","event":event(4)}));
    assert_eq!(replayed["revision"], 1, "{replayed}");
    let kept = session.ask(json!({"id":17,"op":"retire","event":event(4)}));
    assert_eq!(kept["status"], "committed", "{kept}");
    assert_eq!(
        session.ask(json!({"id":18,"op":"pending"})),
        json!({"status":"journal","entries":[]})
    );
    let cleared = session.ask(json!({"id":19,"op":"clear","event":event(4)}));
    assert_eq!(cleared["status"], "cleared");
    let unknown = session.fail(json!({"id":20,"op":"probe","event":event(4)}));
    assert_eq!(unknown["journal"], "unknown", "{unknown}");
    session.close();
}

#[test]
fn retire_deletes_an_undelivered_event_only_after_the_host_returns_its_challenge() {
    let (s, relay) = Relay::start();
    relay.admit(true);
    let created = s.ok(&["create"]);
    let space = relay.through(&s, created["address"].as_str().unwrap());
    let mut session = Session::start(&s, &relay.origin, &[]);
    let connected = session.ask(json!({"id":1,"op":"connect"}));
    assert_eq!(connected["principal"], did(1), "{connected}");
    assert_eq!(connected["deployment"], did(9));
    relay.discard(true);
    let event = hex::encode([2; 32]);
    session.send(json!({
        "id":2,"op":"save","space":space,"entry":"main.tsx","event":event,
        "modules":{"main.tsx":MAIN.replace("./api", "@commonfabric/pattern-language")}
    }));
    let entry = s.dir.path().join(format!("journal/{event}.entry"));
    while !entry.exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    relay.cut();
    let lost = session.receive();
    assert_eq!(lost["failed"], true, "{lost}");
    assert_eq!(lost["reply"]["journaled"], true, "{lost}");
    let connected = session.fail(json!({"id":3,"op":"connect"}));
    assert_eq!(connected["status"], "unreachable", "{connected}");
    session.close();

    relay.discard(false);
    let mut session = Session::start(&s, &relay.origin, &[]);
    let pending = session.fail(json!({"id":1,"op":"clear","event":event}));
    assert_eq!(pending["journal"], "pending", "{pending}");
    for (id, confirmed, status) in [(2, false, "not-recorded"), (20, true, "retired")] {
        session.send(json!({"id":id,"op":"retire","event":event}));
        let asked = session.receive();
        assert_eq!(asked["question"]["kind"], "retire", "{asked}");
        assert_eq!(asked["question"]["terms"]["event"], event.as_str());
        assert!(entry.exists());
        // Another request cannot send the event while its fate is undecided.
        let replay = session.fail(json!({"id":id + 10,"op":"replay","event":event}));
        assert_eq!(replay["journal"], "used", "{replay}");
        let challenge = &asked["question"]["challenge"];
        let answer = json!({"id":id,"op":"answer","challenge":challenge,"confirmed":confirmed});
        session.send(answer);
        assert_eq!(session.receive()["reply"]["status"], status);
        assert_eq!(entry.exists(), !confirmed);
    }
    session.close();
}

#[test]
fn a_recovering_session_replaces_a_lost_connection_and_reopens_its_follows() {
    let (s, relay) = Relay::start();
    let (space, saved) = release_fixture(&s);
    let app = s.ok(&["instantiate", &space, saved["lineage"].as_str().unwrap()])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    append_item(&s, &app, "one");
    let count = format!("{}/count", relay.through(&s, &app));
    let space = relay.through(&s, &space);
    // An entry that cannot be read concerns its own event alone.
    let damaged = "61".repeat(32);
    let journal = s.dir.path().join("journal");
    std::fs::create_dir_all(&journal).unwrap();
    std::fs::write(journal.join(format!("{damaged}.entry")), "").unwrap();
    let mut session = Session::start(&s, &relay.origin, &["--recover"]);
    assert_eq!(
        session.receive(),
        json!({"id":0,"reply":{"status":"ready"}})
    );

    // Nothing can be sent yet, so a write is known not to have arrived.
    let read = session.fail(json!({"id":1,"op":"read","address":count}));
    assert_eq!(read["status"], "unreachable", "{read}");
    let root = json!({
        "id":2,"op":"set_root","space":space,"instance":app.rsplit(':').next(),
        "event":"51".repeat(32)
    });
    let write = session.fail(root.clone());
    assert_eq!(write["journaled"], false, "{write}");

    relay.admit(true);
    let connected = session.ask(json!({"id":3,"op":"connect"}));
    assert_eq!(connected["principal"], did(1), "{connected}");
    assert_eq!(connected["deployment"], did(9));

    // A follow that loses its connection before its first window is reopened
    // without a request from the host.
    relay.discard(true);
    session.send(json!({"id":4,"op":"follow","address":count}));
    relay
        .discarded
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap();
    relay.discard(false);
    relay.cut();
    let line = session.receive();
    assert_eq!(line["reply"]["status"], "interrupted", "{line}");
    let line = session.receive();
    assert_eq!(line["id"], 4);
    let first = &line["reply"];
    assert_eq!(first["status"], "first", "{first}");

    // Asking whom the session acts as leaves the follow alone. A new
    // connection interrupts it.
    let kept = session.ask(json!({"id":5,"op":"connect","keep":true}));
    assert_eq!(kept, connected);
    session.send(json!({"id":6,"op":"connect"}));
    let mut lines = [session.receive(), session.receive(), session.receive()];
    lines.sort_by_key(|line| line["id"].as_u64());
    assert_eq!(lines[0]["reply"]["status"], "interrupted", "{lines:?}");
    assert_eq!(lines[1]["reply"]["edits"], first["edits"], "{lines:?}");
    assert_eq!(lines[2]["reply"], connected, "{lines:?}");

    // The connection comes back at once.
    relay.cut();
    let line = session.receive();
    assert_eq!(line["id"], 4);
    assert_eq!(line["reply"]["status"], "interrupted", "{line}");
    assert_eq!(line["reply"]["error"]["status"], "unreachable", "{line}");
    let again = session.receive();
    assert_eq!(again["reply"]["edits"], first["edits"], "{again}");

    // The connection stays away until the host asks for something.
    relay.admit(false);
    relay.cut();
    let line = session.receive();
    assert_eq!(line["reply"]["status"], "interrupted", "{line}");
    let read = session.fail(json!({"id":7,"op":"read","address":count}));
    assert_eq!(read["status"], "unreachable", "{read}");
    relay.admit(true);
    session.send(json!({"id":9,"op":"read","address":count}));
    let mut lines = [session.receive(), session.receive()];
    lines.sort_by_key(|line| line["id"].as_u64());
    assert_eq!((&lines[0]["id"], &lines[1]["id"]), (&json!(4), &json!(9)));
    for line in &lines {
        assert_eq!(line["reply"]["edits"], first["edits"], "{line}");
    }
    session.close();
}

#[test]
fn a_follow_goes_on_through_a_pattern_update_and_ends_with_its_instance() {
    let s = Server::start();
    let (space, app, saved) = install_newest(&s, NEWEST);
    let newest = format!("{app}/newest");
    let mut session = Session::start(&s, &s.origin, &["--recover"]);
    assert_eq!(session.receive()["reply"]["status"], "ready");
    session.send(json!({"id":1,"op":"follow","address":newest,"compact":true}));
    let first = session.receive();
    assert_eq!(first["reply"]["status"], "first", "{first}");
    assert_eq!(first["reply"]["plan_hash"], saved["plan_hash"], "{first}");

    let mut lock = saved["lock"].as_str().unwrap().to_owned();
    let mut upgrade = |revision: &str, more: &str| {
        fs::write(s.dir.path().join("lock"), &lock).unwrap();
        let next = NEWEST.replace(
            "  count:s.items.length,",
            &format!("  count:s.items.length,\n{more}"),
        );
        assert_ne!(next, NEWEST);
        fs::write(s.dir.path().join("main.tsx"), next).unwrap();
        let saved = s.ok(&[
            "save",
            &space,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--revision",
            revision,
        ]);
        lock = saved["lock"].as_str().unwrap().to_owned();
        let again = session.receive();
        assert_eq!(again["id"], 1);
        assert_eq!(again["reply"]["status"], "first", "{again}");
        assert_eq!(again["reply"]["plan_hash"], saved["plan_hash"], "{again}");
    };
    upgrade("1", "  twice:s.items.length * 2,");
    upgrade(
        "2",
        "  twice:s.items.length * 2,\n  thrice:s.items.length * 3,",
    );

    s.ok(&["remove", &space, &app]);
    let ended = session.receive();
    assert_eq!(ended["failed"], true, "{ended}");
    assert_eq!(ended["reply"]["status"], "not-found", "{ended}");
    assert_eq!(ended["reply"]["connected"], true, "{ended}");
    session.close();
}

/// A server allows one session 256 subscriptions by default.
#[test]
fn a_session_follows_more_views_than_one_server_session_allows() {
    const FOLLOWS: u64 = 257;
    let s = Server::start();
    let (space, saved) = release_fixture(&s);
    let app = s.ok(&["instantiate", &space, saved["lineage"].as_str().unwrap()])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let count = format!("{app}/count");
    let mut session = Session::start(&s, &s.origin, &[]);
    for id in 1..=FOLLOWS {
        session.send(json!({"id":id,"op":"follow","address":count}));
    }
    for _ in 1..=FOLLOWS {
        let line = session.receive();
        assert_eq!(line["reply"]["status"], "first", "{line}");
    }
    session.ask(json!({"id":FOLLOWS + 1,"op":"read","address":count}));
    append_item(&s, &app, "one");
    let changed: std::collections::BTreeSet<_> = (1..=FOLLOWS)
        .map(|_| {
            let line = session.receive();
            assert_eq!(line["reply"]["status"], "delta", "{line}");
            line["id"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(changed.len() as u64, FOLLOWS);
    session.close();
}

/// While the host reads nothing, output fills the pipe and the session stops.
/// Every follow must still reach the newest state once the host reads again.
#[test]
fn follows_catch_up_after_the_host_stops_reading() {
    const WRITES: u64 = 150;
    let s = Server::start();
    let (space, saved) = release_fixture(&s);
    let app = s.ok(&["instantiate", &space, saved["lineage"].as_str().unwrap()])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let count = format!("{app}/count");
    let mut follower = Session::start(&s, &s.origin, &["--recover"]);
    assert_eq!(follower.receive()["reply"]["status"], "ready");
    for id in 1..=3 {
        follower.send(json!({"id":id,"op":"follow","address":count,"labeled":true}));
        assert_eq!(follower.receive()["reply"]["status"], "first");
    }
    let mut writer = Session::start(&s, &s.origin, &[]);
    for id in 1..=WRITES {
        let reply = writer.ask(json!({
            "id":id,"op":"call","address":format!("{app}/add"),"args":{"title":"row"},
            "event":format!("{id:064x}")
        }));
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    writer.close();
    let newest = |line: &Value| {
        line["reply"]["edits"].as_array().is_some_and(|edits| {
            edits.iter().any(|edit| {
                edit["fields"].as_object().is_some_and(|fields| {
                    fields.values().any(|value| *value == json!(WRITES as f64))
                })
            })
        })
    };
    // Read on another thread, so that a follow that stops fails the test.
    let Session {
        mut process,
        stdin,
        lines,
    } = follower;
    let (sender, deliveries) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            let _ = sender.send(serde_json::from_str::<Value>(&line).unwrap());
        }
    });
    let mut behind = std::collections::BTreeSet::from([1, 2, 3]);
    while !behind.is_empty() {
        let line = deliveries
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("{behind:?} never reached the newest state"));
        assert!(line.get("failed").is_none(), "{line}");
        if newest(&line) {
            behind.remove(&line["id"].as_u64().unwrap());
        }
    }
    drop(stdin);
    assert!(process.0.wait().unwrap().success());
}

#[test]
fn recovery_requires_a_pinned_deployment() {
    let s = Server::start();
    let output = s
        .command(1, &["session", "--recover"])
        .env_remove("CF_DEPLOYMENT")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn a_reviewed_call_needs_the_flag_and_the_answer_to_its_own_question() {
    let s = Server::start();
    let created = s.ok(&["create"]);
    let grant = format!("{}/grant", created["space_instance"].as_str().unwrap());
    let subject = did(2)
        .parse::<commonfabric_core_identity::MlDsa65Did>()
        .unwrap();
    let args = json!({"subject":hex::encode(subject.digest()),"role":1});
    let call = |id: u64, op: &str| {
        json!({
            "id":id,"op":op,"address":grant,"args":args,"surface":"native",
            "event":hex::encode([id as u8; 32])
        })
    };
    let mut session = Session::start(&s, &s.origin, &[]);
    let refused = session.fail(call(1, "call_reviewed"));
    assert_eq!(refused["status"], "usage", "{refused}");
    session.close();

    let mut session = Session::start(&s, &s.origin, &["--relay-review"]);
    let plain = session.fail(call(2, "call"));
    assert_eq!(plain["class"], "evidence", "{plain}");
    assert_eq!(plain["journaled"], false, "{plain}");
    let mut decide = |id: u64, answer: &dyn Fn(&Value) -> Value| {
        session.send(call(id, "call_reviewed"));
        let asked = session.receive();
        assert_eq!(asked["id"], id, "{asked}");
        assert_eq!(asked["question"]["kind"], "review", "{asked}");
        let terms = &asked["question"]["terms"];
        let created = terms["created_at_ms"].as_u64().unwrap();
        let confirm = terms["confirm_by_ms"].as_u64().unwrap();
        let expires = terms["expires_at_ms"].as_u64().unwrap();
        assert!(created < confirm && confirm < expires, "{terms}");
        assert_eq!(
            expires - created,
            commonfabric_core_protocol::interaction::ACT_LIFETIME_MS
        );
        session.send(answer(&asked["question"]["challenge"]));
        session.receive()["reply"]["status"].clone()
    };
    let wrong = "00".repeat(16);
    for (id, answer) in [
        (
            3,
            json!({"id":3,"op":"answer","challenge":wrong,"confirmed":true}),
        ),
        (4, json!({"id":4,"op":"answer","confirmed":true})),
    ] {
        assert_ne!(decide(id, &|_| answer.clone()), "committed");
    }
    assert_ne!(
        decide(5, &|challenge| json!({
            "id":5,"op":"answer","challenge":challenge,"confirmed":"true"
        })),
        "committed"
    );
    let status = decide(
        6,
        &|challenge| json!({"id":6,"op":"answer","challenge":challenge,"confirmed":true}),
    );
    assert_eq!(status, "committed");

    // Closed input declines a question that is still open.
    session.send(call(7, "call_reviewed"));
    let asked = session.receive();
    assert_eq!(asked["question"]["kind"], "review");
    session.stdin.take();
    let declined = session.receive();
    assert_eq!(declined["id"], 7);
    assert_ne!(declined["reply"]["status"], "committed", "{declined}");
    session.close();
}

/// A literal search, an authored offset, and a second instance exercise
/// the same subscription path as parameterized mail search.
fn search_window(s: &Server, size: usize) -> u64 {
    let source = NEWEST
        .replace("import {pattern,", "import {searchText,pattern,")
        .replace(
            "  count:s.items.length,",
            r#"  mapped:(q:string)=>searchText(s.items,q,{fields:r=>[r.key]}).slice(0,5).map(h=>h.row.key),
  total:searchText(s.items,"word",{fields:(row)=>[row.key]}).length,
  hits:searchText(s.items,"word",{fields:(row)=>[row.key]}).slice(3,8),
  past:searchText(s.items,"word",{fields:(row)=>[row.key]}).slice(1000,1010),"#,
        );
    let (space, app, saved) = install_newest(s, &source);
    let other = s.ok(&["instantiate", &space, saved["lineage"].as_str().unwrap()])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    for start in (0..size).step_by(250) {
        let rows = (start..size.min(start + 250))
            .map(|n| json!({"0":n,"1":format!("word k{n}")}))
            .collect::<Vec<_>>();
        let reply = call(s, &format!("{app}/fill"), json!({"0":rows}));
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    for address in [format!("{other}/hits"), format!("{app}/past")] {
        let reply = s.ok(&["read", &address]);
        assert_eq!(reply["rows"].as_array().map(Vec::len), Some(0), "{reply}");
    }
    let mapped = s.ok(&[
        "read",
        &format!("{app}/mapped"),
        "--parameters",
        "01000000040400000077006f0072006400",
    ]);
    assert_eq!(column(&mapped).len(), 5);
    let count = s.ok(&["read", &format!("{app}/total")]);
    assert_eq!(scalar(&count).as_f64(), Some(1000.0), "{count}");
    let cursor = parse_lenient(count["rows"][0].as_str().unwrap(), None).unwrap();
    let Some(commonfabric_core_client::Entity::Row(id)) = cursor.entity() else {
        panic!("Missing count row identity")
    };
    let rest = s.ok(&["read", &format!("{app}/total"), "--after", &hex::encode(id)]);
    assert_eq!(rest["rows"], json!([]), "{rest}");
    let log = work(s, "subscribe", || {
        let reply = s.ok(&["read", &format!("{app}/hits")]);
        assert_eq!(reply["rows"].as_array().map(Vec::len), Some(5), "{reply}");
    });
    assert!(!log.is_empty());
    log.iter()
        .map(|record| record["rows_decoded"].as_u64().unwrap())
        .sum()
}

#[test]
fn text_search_decodes_only_its_window() {
    let decoded = search_window(&Server::counting_loads(), 1250);
    assert_eq!(decoded, 5);
}

#[test]
fn text_search_matches_the_full_projection_beyond_the_array_limit() {
    search_window(&Server::checking_loads(), 4250);
}

/// The comparison `b.at - a.at` finds the two zeros equal, so a stable sort
/// keeps them in the collection's order. The index ties them too, and the
/// window answers as the whole relation does.
#[test]
fn a_window_over_both_zeros_answers_as_the_whole_relation() {
    let s = Server::checking_loads();
    let (_, app, _) = install_newest(&s, NEWEST);
    let rows = (0..10)
        .map(|n| json!({"0": if n < 5 { -0.0 } else { 0.0 }, "1": format!("k{n}")}))
        .collect::<Vec<_>>();
    let reply = call(&s, &format!("{app}/fill"), json!({"0": rows}));
    assert_eq!(reply["status"], "committed", "{reply}");
    let window = s.ok(&["read", &format!("{app}/newest")]);
    assert_eq!(window["rows"].as_array().map(Vec::len), Some(5), "{window}");
    let keys = s.ok(&["read", &format!("{app}/newestKeys")]);
    assert_eq!(
        column(&keys),
        (0..5).map(|n| json!(format!("k{n}"))).collect::<Vec<_>>()
    );
}

/// A store written before its pattern had the window gains the window's
/// index when the instance is upgraded, and the window is read from it.
/// Returns the rows the reader read for the read of the window.
fn upgraded_window(s: &Server) -> u64 {
    let before = NEWEST
        .replace(
            "  newest:s.items.toSorted((a,b)=>b.at-a.at).slice(0,5),\n",
            "",
        )
        .replace(
            "  newestKeys:s.items.toSorted((a,b)=>b.at-a.at).slice(0,5).map((item)=>item.key),\n",
            "",
        );
    assert_ne!(before, NEWEST);
    let (space, app, saved) = install_newest(s, &before);
    let rows = (0..600)
        .map(|n| json!({"0": n, "1": format!("k{n}")}))
        .collect::<Vec<_>>();
    let reply = call(s, &format!("{app}/fill"), json!({"0": rows}));
    assert_eq!(reply["status"], "committed", "{reply}");
    fs::write(s.dir.path().join("lock"), saved["lock"].as_str().unwrap()).unwrap();
    fs::write(s.dir.path().join("main.tsx"), NEWEST).unwrap();
    let upgraded = s.ok(&[
        "save",
        &space,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    assert_ne!(upgraded["plan_hash"], saved["plan_hash"]);
    let keys = s.ok(&["read", &format!("{app}/newestKeys")]);
    assert_eq!(
        column(&keys),
        (595..600)
            .rev()
            .map(|n| json!(format!("k{n}")))
            .collect::<Vec<_>>()
    );
    let mut window = Value::Null;
    let read = rows_read(s, "subscribe", || {
        window = s.ok(&["read", &format!("{app}/newest")]);
    });
    assert_eq!(window["rows"].as_array().map(Vec::len), Some(5), "{window}");
    read
}

#[test]
fn an_upgrade_that_adds_a_window_reads_it_from_its_index() {
    let read = upgraded_window(&Server::counting_loads());
    assert!(
        read < 100,
        "rows read for a window of five over 600 rows: {read}"
    );
}

#[test]
fn an_upgrade_that_adds_a_window_answers_as_the_whole_relation() {
    upgraded_window(&Server::checking_loads());
}

/// Each message refers to its text, and one can quote another.
const ROOM: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Body { text:string }
interface Message { body?:Body; quote?:Message }
interface State { bodies:Default<Body[],[]>; messages:Default<Message[],[]> }
const post = handler<{text:string;time:number},State>(({text,time},s)=>{
  if (time < 0) throw new Error("No time.");
  s.bodies.push({text});
  const body = s.bodies.at(-1);
  if (body === undefined) throw new Error("No body.");
  s.messages.push({body});
});
const repeat = handler<void,State>((_,s)=>{
  const last = s.messages.at(-1);
  if (last === undefined) throw new Error("No message.");
  s.messages.push({body:last.body,quote:last});
});
export const Room = pattern((s:PatternState<State>)=>({
  post:post(s),
  repeat:repeat(s),
  said:s.messages.map((m)=>m.body?.text ?? ""),
}));
"#;

#[test]
fn stored_references_stay_good_when_their_entity_takes_a_field() {
    takes_a_time("number");
}

/// The server then says that the author's own event wrote the time. The text
/// from before has none, so nobody has to say who wrote it.
#[test]
fn an_entity_in_use_takes_an_optional_field_that_only_its_author_writes() {
    takes_a_time("AuthoredByCurrentUser<WriteAuthorizedBy<number,typeof post>>");
}

/// Texts in a room that is in use get the time at which they were posted.
fn takes_a_time(time: &str) {
    let s = Server::start();
    let (space, app, saved) = install_newest(&s, ROOM);
    let send = |verb: &str, arguments: Value| {
        let reply = s.ok(&["call", &format!("{app}/{verb}"), &arguments.to_string()]);
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    let read = |view: &str| column(&s.ok(&["read", &format!("{app}/{view}")]));
    send("post", json!({"text":"First","time":1}));

    let next = ROOM
        .replace(
            "import {",
            "import {type AuthoredByCurrentUser,type WriteAuthorizedBy,",
        )
        .replace(
            "{ text:string }",
            &format!("{{ text:string; posted?:{time} }}"),
        )
        .replace("push({text})", "push({text,posted:time})")
        .replace(
            "  said:",
            "  times:s.messages.map((m)=>m.body?.posted ?? 0),\n  said:",
        );
    fs::write(s.dir.path().join("lock"), saved["lock"].as_str().unwrap()).unwrap();
    fs::write(s.dir.path().join("main.tsx"), next).unwrap();
    s.ok(&[
        "save",
        &space,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    // The text from before has no time. The next one has its own, also where
    // another message refers to it again.
    assert_eq!(read("said"), [json!("First")]);
    send("post", json!({"text":"Second","time":2}));
    send("repeat", json!({}));
    assert_eq!(
        read("said"),
        [json!("First"), json!("Second"), json!("Second")]
    );
    let times: Vec<_> = read("times").iter().map(Value::as_f64).collect();
    assert_eq!(times, [Some(0.0), Some(2.0), Some(2.0)]);
}

/// A row from before takes a value in the new field, but only from the person
/// whose authorship the field requires.
#[test]
fn an_old_row_takes_the_new_field_from_its_author_and_from_nobody_else() {
    let s = Server::start();
    let (space, app, saved) = install_newest(&s, ROOM);
    let stamp = |person: u8, time: u32, code: i32| {
        let arguments = json!({"text":"First","time":time}).to_string();
        s.run(person, &["call", &format!("{app}/stamp"), &arguments], code)
    };
    let times = || {
        let read = column(&s.ok(&["read", &format!("{app}/times")]));
        read.iter().map(Value::as_f64).collect::<Vec<_>>()
    };
    let first = json!({"text":"First","time":1}).to_string();
    s.ok(&["call", &format!("{app}/post"), &first]);
    s.ok(&["grant", &space, &did(2), "writer", "--confirm-stdin"]);

    let field = format!(
        r#"{{ text:string; posted?:AuthoredByCurrentUser<RequiresIntegrity<WriteAuthorizedBy<number,typeof stamp>,readonly [{{kind:"authored-by";subject:"{}"}}]>> }}"#,
        did(1)
    );
    let next = ROOM
        .replace(
            "import {",
            "import {type AuthoredByCurrentUser,type RequiresIntegrity,type WriteAuthorizedBy,",
        )
        .replace("{ text:string }", &field)
        .replace(
            "const repeat = ",
            r#"const stamp = handler<{text:string;time:number},State>(({text,time},s)=>{
  const body = s.bodies.find((body)=>body.text === text);
  if (body === undefined) throw new Error("No text.");
  body.posted = time;
});
const repeat = "#,
        )
        .replace(
            "  said:",
            "  stamp:stamp(s),\n  times:s.bodies.map((body)=>body.posted ?? 0),\n  said:",
        );
    fs::write(s.dir.path().join("lock"), saved["lock"].as_str().unwrap()).unwrap();
    fs::write(s.dir.path().join("main.tsx"), next).unwrap();
    s.ok(&[
        "save",
        &space,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    let said = || column(&s.ok(&["read", &format!("{app}/said")]));
    assert_eq!(said(), [json!("First")]);
    assert_eq!(stamp(2, 5, 27)["class"], "evidence");
    assert_eq!(stamp(1, 6, 0)["status"], "committed");
    assert_eq!(times(), [Some(6.0)]);
    // The value that is there does not open the field to somebody else.
    assert_eq!(stamp(2, 7, 27)["class"], "evidence");
    assert_eq!(times(), [Some(6.0)]);
    assert_eq!(said(), [json!("First")]);
}

const APPENDED: &str = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type Item = {key:string};
type State = {items:Default<Item[],[]>};
const fill = handler<{keys:string[]},State>(({keys},s)=>{
  for (const key of keys) s.items.push({key});
});
const drop = handler<{key:string},State>(({key},s)=>{
  const stored = s.items.find((item)=>item.key === key);
  if (stored !== undefined) s.items.remove(stored);
});
export const List = pattern((s:PatternState<State>)=>({
  fill:fill(s),
  drop:drop(s),
  keys:s.items.map((item)=>item.key),
}));
"#;

#[test]
fn explicit_rows_replace_an_empty_collection_default() {
    let s = Server::start();
    let (space, app, saved) = install_newest(&s, APPENDED);
    let lineage = saved["lineage"].as_str().unwrap();
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let relation = lock["relations"]["active"]["entry#List.items"].to_string();
    let field = lock["fields"][&relation]["active"]["key"].to_string();
    let create = |items: Value, code| {
        s.run(
            1,
            &[
                "instantiate",
                &space,
                lineage,
                "--bindings",
                &json!({"items":items}).to_string(),
            ],
            code,
        )
    };
    let keys = |app: &str| column(&s.ok(&["read", &format!("{app}/keys")]));
    let supplied = create(
        json!([{(field.as_str()):"b"},{(field.as_str()):"a"},{(field.as_str()):"b"}]),
        0,
    );
    let supplied = supplied["instance"].as_str().unwrap();
    assert_eq!(keys(supplied), ["b", "a", "b"]);
    let removed = call(&s, &format!("{supplied}/drop"), json!({"0":"b"}));
    assert_eq!(removed["status"], "committed");
    assert_eq!(keys(supplied), ["a", "b"]);
    let empty = create(json!([]), 0);
    let empty = empty["instance"].as_str().unwrap();
    assert!(keys(empty).is_empty());
    let added = call(&s, &format!("{empty}/fill"), json!({"0":["c"]}));
    assert_eq!(added["status"], "committed");
    assert_eq!(keys(empty), ["c"]);
    assert!(keys(&app).is_empty());
    for bad in [
        json!([{}]),
        json!([{(field.as_str()):true}]),
        json!([{"9999999":"a"}]),
    ] {
        assert_eq!(create(bad, 4)["class"], "invalid");
    }
}

#[test]
fn empty_collection_arguments_use_their_own_locked_paths() {
    let s = Server::start();
    let (space, app, saved) = install_newest(
        &s,
        r#"import {pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {
  left:Default<{key:string}[],[]>;
  right:Default<{key:string}[],[]>;
  title:Default<string,"Board">;
};
export const Lists = pattern((s:PatternState<State>)=>({
  leftKeys:s.left.map(item=>item.key),
  rightKeys:s.right.map(item=>item.key),
  title:s.title,
}));"#,
    );
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let row = |name: &str, key: &str| {
        let path = format!("entry#Lists.{name}");
        let id = lock["relations"]["active"][path].to_string();
        let field = lock["fields"][id]["active"]["key"].to_string();
        json!({(field):key})
    };
    let input = json!({"left":[row("left","A")],"right":[row("right","B")]});
    let both = s.ok(&[
        "instantiate",
        &space,
        saved["lineage"].as_str().unwrap(),
        "--bindings",
        &input.to_string(),
    ]);
    let both = both["instance"].as_str().unwrap();
    assert_eq!(column(&s.ok(&["read", &format!("{both}/leftKeys")])), ["A"]);
    assert_eq!(
        column(&s.ok(&["read", &format!("{both}/rightKeys")])),
        ["B"]
    );
    assert!(column(&s.ok(&["read", &format!("{app}/leftKeys")])).is_empty());
}

/// The rows of these collections have an owner or a writer, which a creation cannot
/// name. An empty list has no rows. It is the default that the collection declares.
#[test]
fn a_private_or_protected_collection_takes_an_empty_list_at_creation() {
    let private = APPENDED
        .replace("type Default", "type Default, type PerUser")
        .replace(
            "items:Default<Item[],[]>",
            "items:PerUser<Default<Item[],[]>>",
        );
    let protected = APPENDED
        .replace(
            "type Default",
            "type Default, type AuthoredByCurrentUser, type WriteAuthorizedBy",
        )
        .replace(
            "{key:string};\ntype State",
            "{key:AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof fill>>};\ntype State",
        );
    for source in [private, protected] {
        let s = Server::start();
        let (space, app, saved) = install_newest(&s, &source);
        let keys = |app: &str| column(&s.ok(&["read", &format!("{app}/keys")]));
        assert!(keys(&app).is_empty());
        let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
        let relation = lock["relations"]["active"]["entry#List.items"].to_string();
        let field = lock["fields"][&relation]["active"]["key"].to_string();
        let create = |items: Value, code| {
            let bindings = json!({"items":items}).to_string();
            let lineage = saved["lineage"].as_str().unwrap();
            s.run(
                1,
                &["instantiate", &space, lineage, "--bindings", &bindings],
                code,
            )
        };
        let empty = create(json!([]), 0);
        let empty = empty["instance"].as_str().unwrap();
        assert!(keys(empty).is_empty());
        let added = call(&s, &format!("{empty}/fill"), json!({"0":["c"]}));
        assert_eq!(added["status"], "committed");
        assert_eq!(keys(empty), ["c"]);
        assert_eq!(create(json!([{(field):"c"}]), 4)["class"], "invalid");
    }
}

#[test]
fn collection_defaults_are_stored_once_per_instance() {
    let s = Server::start();
    let source = APPENDED.replace("Item[],[]", r#"Item[],[{key:"a"},{key:"a"},{key:"b"}]"#);
    let (space, app, saved) = install_newest(&s, &source);
    let keys = |s: &Server, app: &str| column(&s.ok(&["read", &format!("{app}/keys")]));
    assert_eq!(keys(&s, &app), ["a", "a", "b"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let relation = lock["relations"]["active"]["entry#List.items"].to_string();
    let field = lock["fields"][&relation]["active"]["key"].to_string();
    for (items, expected) in [(json!([]), vec![]), (json!([{(field):"c"}]), vec!["c"])] {
        let other = s.ok(&[
            "instantiate",
            &space,
            lineage,
            "--bindings",
            &json!({"items":items}).to_string(),
        ]);
        assert_eq!(keys(&s, other["instance"].as_str().unwrap()), expected);
    }
    let commit = |name: &str, args| {
        let reply = call(&s, &format!("{app}/{name}"), args);
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    commit("drop", json!({"0":"a"}));
    commit("fill", json!({"0":["c"]}));
    assert_eq!(keys(&s, &app), ["a", "b", "c"]);
    for key in ["a", "b", "c"] {
        commit("drop", json!({"0":key}));
    }
    assert!(keys(&s, &app).is_empty());
    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    let app = app.replace(&host, &s.origin.replace("ws://", "cf://"));
    assert!(keys(&s, &app).is_empty());
}

#[test]
fn append_overflow_renumbers_the_stored_prefix_and_invalidates_a_full_tail() {
    use commonfabric_core_store::binding::Store;
    for high in [u64::MAX - 1, u64::MAX - 2] {
        let mut s = Server::checking_loads();
        let (space, app, _) = install_newest(&s, APPENDED);
        let db = s.database(&space);
        let address = |s: &Server| {
            app.replace(
                app.split('/').nth(2).unwrap(),
                s.origin.strip_prefix("ws://").unwrap(),
            )
        };
        let fill = |s: &Server, keys: &[&str]| {
            let reply = call(s, &format!("{}/fill", address(s)), json!({"0":keys}));
            assert_eq!(reply["status"], "committed", "{reply}");
        };
        let stop = |mut server: Server| {
            server._process.0.kill().unwrap();
            server._process.0.wait().unwrap();
            server.dir
        };
        let start = |dir| Server::try_launch_with(dir, 9, "in-process", Some(true)).unwrap();
        fill(&s, &["a", "b"]);
        let dir = stop(s);
        let mut store = Store::open(&db).unwrap();
        let (key, mut prefix) = store
            .read(|snapshot| {
                for key in snapshot.relations() {
                    let rows = snapshot.scan_relation(key)?;
                    if rows.len() == 2 && rows.iter().all(|row| row.occurrence.is_some()) {
                        return Ok((key, rows));
                    }
                }
                panic!("missing collection")
            })
            .unwrap();
        prefix.sort_by_key(|row| row.occurrence.clone());
        store
            .write(|writer| {
                for (row, position) in prefix.iter_mut().zip([high, 1]) {
                    row.occurrence = Some(position.to_be_bytes().to_vec());
                    writer.upsert(key, row)?;
                }
                Ok(())
            })
            .unwrap();
        store.park().unwrap();
        s = start(dir);
        fill(&s, &["c", "d"]);
        fill(&s, &["e"]);
        let dir = stop(s);
        let store = Store::open(&db).unwrap();
        let rows = store.read(|snapshot| snapshot.scan_relation(key)).unwrap();
        let position = |row: &commonfabric_core_store::binding::Row| {
            u64::from_be_bytes(row.occurrence.as_deref().unwrap().try_into().unwrap())
        };
        let mut positions = rows.iter().map(position).collect::<Vec<_>>();
        positions.sort();
        assert_eq!(positions, [0, 1, 2, 3, 4]);
        for (row, expected) in prefix.iter().zip([1, 0]) {
            assert_eq!(
                position(rows.iter().find(|r| r.id == row.id).unwrap()),
                expected
            );
        }
        drop(store);
        s = start(dir);
        let read = s.ok(&["read", &format!("{}/keys", address(&s))]);
        assert_eq!(column(&read), ["b", "a", "c", "d", "e"]);
    }
}

#[test]
fn reference_only_verbs_admit_nested_rows_and_reject_absent_targets() {
    let s = Server::checking_loads();
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    let code = r#"import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Item {title:string}
interface State {items:Default<Item[],[]>;note:Default<string,''>}
const add=handler<void,State>((_,s)=>{s.items.push({title:'one'});});
const remove=handler<void,State>((_,s)=>{const row=s.items.find((item)=>item.title==='one');if(row!==undefined)s.items.remove(row);});
const echo=handler<{item:Item},State>(({item})=>{return item;});
const mark=handler<{box:{item:Item}},Pick<State,'note'>>(({box},s)=>{s.note='kept';return box.item;});
const accept=handler<{box:{items:Item[]}},Pick<State,'note'>>(({box},s)=>{s.note='array';});
export const List=pattern((s:PatternState<State>)=>({add:add(s),remove:remove(s),echo:echo(s),mark:mark(s),accept:accept(s),note:s.note}));"#;
    fs::write(s.dir.path().join("list.ts"), code).unwrap();
    let saved = s.ok(&["save", &space, "list.ts", "--lock", "test.lock"]);
    let lock: Value =
        serde_json::from_slice(&fs::read(s.dir.path().join("test.lock")).unwrap()).unwrap();
    let relation = lock["relations"]["active"]["entry#List.items"]
        .as_u64()
        .unwrap();
    let app = s.ok(&["instantiate", &space, saved["lineage"].as_str().unwrap()])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let add = call(&s, &format!("{app}/add"), json!({}));
    let address = add["minted"][0].as_str().unwrap();
    // Each CLI call opens a fresh session with no previously delivered row IDs.
    let echo = call(&s, &format!("{app}/echo"), json!({"item":address}));
    assert_eq!(echo["result"], address, "{echo}");
    let nested = call(&s, &format!("{app}/accept"), json!({"box":{"0":[address]}}));
    assert_eq!(nested["status"], "committed", "{nested}");
    assert_eq!(
        s.ok(&["replay", nested["client_event_id"].as_str().unwrap()])["status"],
        "committed"
    );
    use commonfabric_core_client::{Client, Credentials, Failure, Journal, random};
    let credentials = std::sync::Arc::new(Credentials {
        signer: SigningKey::from_seed(&[1; 32]),
        chain: vec![],
        scope: None,
        deployment: Some(s.deployment.parse().unwrap()),
    });
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let mut client = Client::connect(
            &s.origin,
            credentials,
            Journal(s.dir.path().join("journal")),
            None,
        )
        .await
        .unwrap();
        client
            .resolve(&parse_lenient(address, None).unwrap())
            .await
            .unwrap();
        for present in [true, false] {
            if !present {
                let reply = client
                    .call(
                        &parse_lenient(&format!("{app}/remove"), None).unwrap(),
                        json!({}),
                        random().unwrap(),
                        &mut |_| Ok(false),
                    )
                    .await
                    .unwrap();
                assert_eq!(reply["status"], "committed");
            }
            for verb in ["echo", "accept", "mark"] {
                let row = json!({"relation":relation,"address":address});
                let args = match verb {
                    "echo" => json!({"0":row}),
                    "mark" => json!({"0":{"0":row}}),
                    _ => json!({"0":{"0":[row]}}),
                };
                let result = client
                    .call(
                        &parse_lenient(&format!("{app}/{verb}"), None).unwrap(),
                        args,
                        random().unwrap(),
                        &mut |_| Ok(false),
                    )
                    .await
                    .unwrap_or_else(|err| err.downcast::<Failure>().unwrap().0);
                if present {
                    assert_eq!(result["status"], "committed", "{result}");
                    if verb != "accept" {
                        assert_eq!(result["result"], address);
                    }
                } else {
                    assert_eq!(result["class"], "not-found", "{result}");
                }
            }
        }
    });
    assert_eq!(scalar(&s.ok(&["read", &format!("{app}/note")])), "kept");
}

/// An event that only appends to a collection reads the same rows whatever
/// the collection holds, and its rows follow those stored before them, also
/// after a row was removed and after the space was opened again.
#[test]
fn an_append_reads_the_same_at_any_store_size_and_keeps_the_order() {
    let mut s = Server::counting_loads();
    let (space, app, _) = install_newest(&s, APPENDED);
    let name = app.rsplit('/').next().unwrap().to_owned();
    let address = |s: &Server| {
        let host = s.origin.strip_prefix("ws://").unwrap();
        let space = space.rsplit('/').next().unwrap();
        format!("cf://{host}/{space}/{name}")
    };
    let keys = |from: usize, to: usize| (from..to).map(|n| format!("k{n}")).collect::<Vec<_>>();
    let committed = |s: &Server, verb: &str, arguments: Value| {
        let reply = call(s, &format!("{}/{verb}", address(s)), arguments);
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    let mut stored = vec![];
    let mut measured = vec![];
    for size in [500, 3_000] {
        while stored.len() < size {
            let next = keys(stored.len(), stored.len() + 500);
            committed(&s, "fill", json!({"0": next}));
            stored.extend(next);
        }
        let last = vec![format!("at{size}")];
        logged(&s, &address(&s));
        measured.push(rows_read(&s, "event", || {
            committed(&s, "fill", json!({"0": last}));
            logged(&s, &address(&s));
        }));
        stored.extend(last);
    }
    assert_eq!(
        measured[0], measured[1],
        "rows read for an append at 500 and at 3,000 rows"
    );

    // The last row goes, and the next append takes its place in the order.
    committed(&s, "drop", json!({"0": stored.pop().unwrap()}));
    committed(&s, "fill", json!({"0": ["after a removal"]}));
    stored.push("after a removal".into());
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    let s = Server::launch(s.dir, 9);
    committed(
        &s,
        "fill",
        json!({"0": ["after a restart", "and one more"]}),
    );
    stored.extend(["after a restart".into(), "and one more".into()]);
    let read = s.ok(&["read", &format!("{}/keys", address(&s)), "--count", "4000"]);
    assert_eq!(column(&read), stored, "the collection's order");
}

/// With `CF_CHECK_LOADS` a read is computed from the relations its view
/// reads and again from every relation, and the server panics where the two
/// differ.
#[test]
fn a_checked_read_loads_every_relation_and_answers_the_same() {
    let s = Server::checking_loads();
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    fs::write(s.dir.path().join("main.tsx"), APART).unwrap();
    let saved = s.ok(&["save", &space, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let app = s.ok(&["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = |name: &str| scalar(&s.ok(&["read", &format!("{app}/{name}")])).clone();
    let reply = call(&s, &format!("{app}/rename"), json!({"0": "kept"}));
    assert_eq!(reply["status"], "committed", "{reply}");
    for _ in 0..2 {
        let reply = call(&s, &format!("{app}/fill"), titles(500, 8));
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let mut note = Value::Null;
    let rows = rows_read(&s, "subscribe", || note = read("note"));
    assert_eq!(note, json!("kept"));
    // The view reads the scalar. The second computation loads the
    // collection too.
    assert!(rows >= 1_000, "{rows}");
    assert_eq!(read("count").as_f64().unwrap() as usize, 1_000);
    let rows = rows_read(&s, "event", || {
        let reply = call(&s, &format!("{app}/rename"), json!({"0":"checked"}));
        assert_eq!(reply["status"], "committed");
        logged(&s, &app);
    });
    assert!(rows >= 1000, "the full handler projection read {rows} rows");
    assert_eq!(read("note"), "checked");
}

/// STORE-13 and STORE-49: admission costs no sync of its own, and the writer
/// claims its epoch when it opens the space, so the one sync of an event is
/// its commit's.
#[test]
fn an_event_syncs_once_and_reads_the_same_at_any_store_size() {
    let s = Server::start();
    let space = s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    fs::write(s.dir.path().join("main.tsx"), APART).unwrap();
    let saved = s.ok(&["save", &space, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let app = s.ok(&["instantiate", &space, lineage])["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let count = || scalar(&s.ok(&["read", &format!("{app}/count")])).clone();
    let rename = |note: &str| {
        let reply = call(&s, &format!("{app}/rename"), json!({"0": note}));
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    rename("before");
    // (rows read, pages read, syncs of the commit, syncs of a new log's
    // header) on the writer for one event.
    let writer = |event: &Value| {
        let count = |name: &str| event["writer"][name].as_u64().unwrap();
        // The log is written in frames of a page and its 24-byte header, and
        // each transaction writes the 32-byte record of how far the log is
        // synced. The first one after a checkpoint emptied the log also writes
        // the log's 32-byte header, and syncs it.
        let records = 32 * count("transactions");
        let header = u64::from(count("bytes_written") % (4096 + 24) == records + 32);
        (
            count("rows_read"),
            count("pages_read"),
            count("syncs") - header,
            header,
        )
    };
    let mut measured = vec![];
    for size in [500, 3_000] {
        while (count().as_f64().unwrap() as usize) < size {
            let reply = call(&s, &format!("{app}/fill"), titles(500, 8));
            assert_eq!(reply["status"], "committed", "{reply}");
        }
        let events = work(&s, "event", || {
            for n in 0..9 {
                rename(&format!("{n} at {size}"));
            }
            logged(&s, &app);
        });
        assert_eq!(events.len(), 9, "{events:?}");
        // The first event after the fill loads the pages an event of this
        // kind touches into the writer's cache.
        measured.push(events[1..].iter().map(writer).collect::<Vec<_>>());
    }
    let stated = "(rows read, pages read, syncs, syncs of a new log's header) on the writer \
        for each of eight events at 500 rows, then at 3,000";
    for &(rows, pages, syncs, _) in measured.iter().flatten() {
        assert_eq!(syncs, 1, "{stated}: {measured:?}");
        assert_eq!(rows, measured[0][0].0, "{stated}: {measured:?}");
        // A page count can differ by the depth of a tree the event appends
        // to, and the writer's cache holds most of what an event reads.
        assert!(pages <= 4, "{stated}: {measured:?}");
    }

    // An administration turn reserves an identifier and claims an epoch of
    // its own. The event after it gives up the rest of its block and its
    // claim, so it syncs a reservation and a claim before its commit. The
    // event after that syncs once again.
    let events = work(&s, "event", || {
        s.ok(&["grant", &space, &did(2), "reader", "--confirm-stdin"]);
        rename("after the grant");
        rename("and after that");
        logged(&s, &app);
    });
    assert_eq!(events.len(), 3, "{events:?}");
    let renames = events[1..].iter().map(|e| writer(e).2);
    assert_eq!(renames.collect::<Vec<_>>(), [3, 1], "{events:?}");
}

fn unified_server() -> Server {
    let (dir, deployment) = unified_deployment();
    serve_unified(dir, deployment, &[])
}

fn unified_deployment() -> (TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let binary = env!("CARGO_BIN_EXE_cf");
    let root = dir.path();
    let init = || {
        let output = Command::new(binary)
            .arg("init")
            .arg(root)
            .args([
                "--creator-key",
                &did(1),
                "--creator-limit",
                "2",
                "--any-creator-limit",
                "1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let deployment = init()["deployment"].as_str().unwrap().to_owned();
    let seed = root.join("deployment.seed");
    let saved = fs::read(&seed).unwrap();
    assert_eq!(saved.len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(seed.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(init()["status"], "found");
    assert_eq!(fs::read(seed).unwrap(), saved);
    (dir, deployment)
}

fn serve_unified(dir: TempDir, deployment: String, settings: &[(&str, &str)]) -> Server {
    serve_program(env!("CARGO_BIN_EXE_cf").as_ref(), dir, deployment, settings)
}

fn serve_program(
    program: &Path,
    dir: TempDir,
    deployment: String,
    settings: &[(&str, &str)],
) -> Server {
    let process = Process(
        Command::new(program)
            .arg("serve")
            .arg(dir.path())
            .env("CF_LISTEN", "127.0.0.1:0")
            .env("CF_COMPILE_MODE", "isolated")
            .envs(settings.iter().copied())
            .env_remove("CF_AUTHORITY")
            .env_remove("CF_SIGNING_SEED_FILE")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    Server::listening(process, dir, deployment)
}

#[test]
fn an_isolated_compile_runs_no_program_that_the_server_wrote() {
    let (dir, deployment) = unified_deployment();
    // A server that writes a program for its child has nowhere to put it.
    let missing = dir.path().join("missing");
    let s = serve_unified(dir, deployment, &[("TMPDIR", missing.to_str().unwrap())]);
    assert_eq!(s.ok(&["home", "setup"])["status"], "committed");
}

/// A build can replace the file of a server that still runs.
#[cfg(target_os = "linux")]
#[test]
fn an_isolated_compile_runs_the_program_of_the_server_after_its_file_was_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, deployment) = unified_deployment();
    let built = Path::new(env!("CARGO_BIN_EXE_cf"));
    // A link and not a copy: a process that another test starts while the copy is
    // written would hold it open for writing, and Linux would refuse to run it. A
    // link has to be on the file system of the build.
    let release = tempfile::tempdir_in(built.parent().unwrap()).unwrap();
    let program = release.path().join("cf");
    fs::hard_link(built, &program).unwrap();
    let s = serve_program(&program, dir, deployment, &[]);
    fs::remove_file(&program).unwrap();
    fs::write(&program, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(s.ok(&["home", "setup"])["status"], "committed");
}

#[test]
fn a_compile_past_its_deadline_is_logged_and_the_next_setup_completes() {
    let (dir, deployment) = unified_deployment();
    let s = serve_unified(dir, deployment, &[("CF_COMPILE_TIMEOUT_MS", "1")]);
    // Use an owner-managed Home to isolate the save. A followed release
    // also asks the server to compare its source in the background.
    let mut lock = commonfabric_core_server::directory::system::HOME_ROOT
        .compiled
        .updated_lock
        .clone();
    lock.lineage = hex::encode([42; 32]);
    fs::write(s.dir.path().join("custom.lock"), lock.to_json().unwrap()).unwrap();
    let setup = ["home", "setup", "--lock", "custom.lock"];
    assert_eq!(s.run(1, &setup, 9)["status"], "fault");
    let Server {
        _process: process,
        dir,
        deployment,
        log,
        ..
    } = s;
    drop(process);
    let failures: Vec<_> = log
        .iter()
        .filter(|line| line.starts_with("Isolated compile failed: "))
        .collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("the child passed its deadline after "),
        "{failures:?}"
    );
    let s = serve_unified(dir, deployment, &[]);
    let home = s.ok(&setup);
    assert_eq!(home["status"], "committed");
    let again = s.ok(&setup);
    assert_eq!(again["status"], "found");
    assert_eq!(again["instance"], home["instance"]);
    assert_eq!(again["proposals"], home["proposals"]);
    drop(s._process);
    assert!(!s.log.iter().any(|l| l.contains("compile failed")));
}

#[test]
fn bundled_home_resumes_after_the_proposals_save_times_out() {
    let (dir, deployment) = unified_deployment();
    let s = serve_unified(dir, deployment, &[("CF_COMPILE_TIMEOUT_MS", "1")]);
    let setup = ["home", "setup"];
    assert_eq!(s.run(1, &setup, 9)["status"], "fault");
    drop(s._process);
    let s = serve_unified(s.dir, s.deployment, &[]);
    let home = s.ok(&setup);
    assert_eq!(home["status"], "found");
    assert!(home["proposals"].is_string());
    let again = s.ok(&setup);
    assert_eq!(again["instance"], home["instance"]);
    assert_eq!(again["proposals"], home["proposals"]);
}

#[test]
fn unified_server_installs_a_live_root_and_bounds_each_creator() {
    let s = unified_server();
    let entry = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../patterns/system/home/main.tsx"
    );
    let setup = ["home", "setup", entry, "--lock", "root.lock"];
    let first = s.ok(&setup);
    assert_eq!(first["status"], "committed");
    let again = s.ok(&setup);
    assert_eq!(again["status"], "found");
    assert_eq!(first["instance"], again["instance"]);
    let inbox = first["proposals"].as_str().unwrap();
    assert_eq!(again["proposals"], inbox);
    assert_eq!(
        s.ok(&["read", &format!("{inbox}/proposals")])["status"],
        "first"
    );
    let base = first["address"].as_str().unwrap();
    let root = format!("{base}/~root");
    let offer = json!({
        "proposalId":"first", "summary":"Review a change", "delegate":did(1),
        "target":root, "verb":"edit", "args":"{}"
    });
    assert_eq!(
        s.ok(&["call", &format!("{inbox}/propose"), &offer.to_string()])["status"],
        "committed"
    );
    let pending = s.ok(&["read", &format!("{inbox}/proposals")]);
    assert!(pending["edits"].to_string().contains("pending"));
    assert_eq!(s.ok(&setup)["proposals"], inbox);
    assert_eq!(s.ok(&["resolve", &root])["address"], first["instance"]);
    for view in ["pendingRuns", "spaces", "activeOffers"] {
        assert_eq!(
            s.ok(&["read", &format!("{root}/{view}")])["status"],
            "first"
        );
    }
    let lock = fs::read_to_string(s.dir.path().join("root.lock")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&lock).unwrap()["lineage"],
        first["lineage"]
    );
    s.ok(&["create"]);
    s.run(1, &["create"], 3);
    for creator in [2, 3] {
        s.run(creator, &["create"], 0);
        s.run(creator, &["create"], 3);
    }
}

#[test]
fn watched_imports_advance_the_revision_and_preserve_the_last_committed_lock() {
    let s = Server::start();
    let dir = s.dir.path();
    let space = s.ok(&["create"]);
    let entry = dir.join("main.tsx");
    let api = dir.join("api.ts");
    let language = "export * from '@commonfabric/pattern-language';";
    fs::write(&entry, MAIN).unwrap();
    fs::write(&api, language).unwrap();
    let mut process = Process(
        s.command(
            1,
            &[
                "save",
                space["address"].as_str().unwrap(),
                "main.tsx",
                "--lock",
                "pattern.lock",
                "--watch",
            ],
        )
        .stdout(Stdio::piped())
        .spawn()
        .unwrap(),
    );
    let stdout = process.0.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let next = || {
        let line = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let write_atomic = |target: &Path, content: &str| {
        let staging = target.with_extension("tmp");
        fs::write(&staging, content).unwrap();
        fs::rename(&staging, target).unwrap();
    };
    let lock = || fs::read_to_string(dir.join("pattern.lock")).unwrap();
    let first = next();
    assert_eq!(first["revision"], 1);
    assert_eq!(first["lock"], lock());
    write_atomic(&api, &format!("{language}\n// edited import\n"));
    let second = next();
    assert_eq!(second["revision"], 2);
    write_atomic(&entry, &MAIN.replace("count:s.", "size:s."));
    assert_eq!(next()["status"], "rejected");
    assert_eq!(second["lock"], lock());
    write_atomic(
        &entry,
        &MAIN.replace("count:s.", "extra:s.items.length,count:s."),
    );
    let third = next();
    assert_eq!(third["revision"], 3);
    assert_ne!(second["lock"], lock());
    assert_eq!(third["lock"], lock());
    drop(process);
    let address = space["address"].as_str().unwrap();
    let last = s.ok(&["save", address, "main.tsx", "--lock", "pattern.lock"]);
    assert_eq!(last["revision"], 4);
}

#[test]
fn fabrichat_accepts_empty_members_by_name_and_permanent_id() {
    let s = Server::start();
    let entry =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system/fabrichat/main.tsx");
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let saved = s.ok(&[
        "save",
        space,
        entry.to_str().unwrap(),
        "--root",
        entry.parent().unwrap().parent().unwrap().to_str().unwrap(),
        "--first",
    ]);
    let lineage = saved["lineage"].as_str().unwrap();
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let id = lock["exports"]["active"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(name, _)| name.starts_with("input:entry#") && name.ends_with(".attachments"))
        .unwrap()
        .1
        .to_string();
    let duplicate = json!({"attachments":[],(id.clone()):[]}).to_string();
    let failure = s.run(
        1,
        &["instantiate", space, lineage, "--bindings", &duplicate],
        2,
    );
    assert!(failure.to_string().contains("Repeated input"));
    for key in ["attachments", &id] {
        let bindings = json!({key:[]}).to_string();
        assert_eq!(
            s.ok(&["instantiate", space, lineage, "--bindings", &bindings])["status"],
            "committed"
        );
    }
}

#[test]
fn exported_verbs_use_fresh_session_defaults_with_and_without_a_root() {
    let s = Server::start();
    for (pattern, verb, args) in [
        (
            "habit-tracker",
            "addHabit",
            json!({"name":"Walk","icon":"W"}),
        ),
        (
            "shared-note",
            "addComment",
            json!({"body":"Good morning","quote":""}),
        ),
    ] {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../../patterns/apps/{pattern}/main.tsx"));
        let entry = entry.to_str().unwrap();
        let created = s.ok(&["create"]);
        let space = created["address"].as_str().unwrap();
        let saved = s.ok(&["save", space, entry, "--first"]);
        let lineage = saved["lineage"].as_str().unwrap();
        let lock = s.dir.path().join(pattern);
        fs::write(&lock, saved["lock"].as_str().unwrap()).unwrap();
        let root = s.ok(&["create", "--root", lineage]);
        let rooted = root["address"].as_str().unwrap();
        s.ok(&[
            "save",
            rooted,
            entry,
            "--first",
            "--lock",
            lock.to_str().unwrap(),
        ]);
        for instance in [
            s.ok(&["instantiate", space, lineage]),
            s.ok(&["instantiate", rooted, lineage, "--root"]),
        ] {
            let app = instance["instance"].as_str().unwrap();
            let reply = s.ok(&["call", &format!("{app}/{verb}"), &args.to_string()]);
            assert_eq!(reply["status"], "committed");
            assert_eq!(reply["minted"].as_array().unwrap().len(), 1);
            let (output, expected) = if verb == "addHabit" {
                ("habits", "Walk")
            } else {
                ("comments", reply["minted"][0].as_str().unwrap())
            };
            let read = s.ok(&["read", &format!("{app}/{output}")]);
            assert!(read["edits"].to_string().contains(expected), "{read}");
        }
    }
}

#[test]
fn topics_checks_final_indexed_values_and_the_original_poster() {
    let s = Server::checking_loads();
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/apps/topics/ui.tsx");
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let saved = s.ok(&["save", space, entry.to_str().unwrap(), "--first"]);
    let installed = s.ok(&["instantiate", space, saved["lineage"].as_str().unwrap()]);
    let app = installed["instance"].as_str().unwrap();
    let invoke = |verb: &str, args| call(&s, &format!("{app}/{verb}"), args);
    let file = |body: &str, rest: &str| {
        invoke(
            "file",
            json!({"rows":[{"author":"Ada","body":body,"continuation":[rest],"title":"Lunch"}]}),
        )
    };
    let first = file("Hello", " world");
    let second = file("Next", "");
    let one = first["minted"][0].as_str().unwrap();
    let two = second["minted"][0].as_str().unwrap();
    let activity = format!("{app}/activity");
    let page = s.ok(&["read", &activity, "--count", "1"]);
    let named = s.ok(&["read", &activity, "--count", "1", "--named"]);
    assert_eq!(named["projection"], page["projection"]);
    assert!(
        named["edits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edit| edit["fields"]["title"] == "Lunch")
    );
    let cursor = two.rsplit_once(':').unwrap().1;
    let next = s.ok(&["read", &activity, "--count", "1", "--after", cursor]);
    for (window, expected) in [(page, two), (next, one)] {
        let placed: Vec<_> = window["edits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|edit| edit["op"] == "place")
            .map(|edit| edit["address"].as_str().unwrap())
            .collect();
        assert_eq!(placed, [expected]);
    }
    assert_eq!(
        invoke("cite", json!({"number":1,"target":one}))["class"],
        "handler"
    );
    let edge = json!({"0":one, "1":two});
    let pair = invoke("mention", json!({"rows":[edge,edge]}));
    assert_eq!(pair["minted"].as_array().unwrap().len(), 1);
    let comment = |text: &str, rest: &str| {
        invoke(
            "comment",
            json!({"rows":[{"0":"Ada","1":[rest],"2":false,"3":text,"4":one}]}),
        )
    };
    assert_eq!(comment(" ", " ")["class"], "handler");
    let posted = comment("", "Hello");
    let link = invoke(
        "link",
        json!({"rows":[{"0":"Ada","1":"  ","2":"web","3":false,"4":one,"5":"https://example.org"}]}),
    );
    s.ok(&["grant", space, &did(2), "writer", "--confirm-stdin"]);
    for (verb, receipt) in [("retractComment", posted), ("retractLink", link)] {
        let item = receipt["minted"][0]
            .as_str()
            .unwrap_or_else(|| panic!("{receipt}"));
        let args = json!({"author":"Ada","item":item}).to_string();
        let target = format!("{app}/{verb}");
        s.run(2, &["call", &target, &args], 24);
        s.ok(&["call", &target, &args]);
    }

    let matches = |text: &str| {
        let mut parameter = vec![1, 0, 0, 0, 4];
        parameter.extend((text.encode_utf16().count() as u32).to_le_bytes());
        parameter.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        s.ok(&[
            "read",
            &format!("{app}/matches"),
            "--parameters",
            &hex::encode(parameter),
        ])
    };
    // Compare the projected labels while the posting index still covers
    // every term. The listing reads the author's name through the hit row.
    assert_eq!(matches("Next")["rows"], json!([two]));

    // A term can outgrow the posting index after joining chunks or folding
    // Unicode. The event still commits and the full term remains searchable.
    let joined = file(&"a".repeat(32750), "b");
    assert_eq!(joined["status"], "committed", "{joined}");
    let outcome = s.ok(&["outcome", joined["client_event_id"].as_str().unwrap()]);
    assert_eq!(outcome["status"], "committed");
    assert_eq!(outcome["minted"], joined["minted"]);
    let author = "և".repeat(11000);
    let folded = invoke(
        "file",
        json!({"rows":[{"0":author,"1":"","2":[],"3":"Hello"}]}),
    );
    assert_eq!(folded["status"], "committed", "{folded}");
    assert_eq!(matches(&author)["rows"].as_array().map(Vec::len), Some(1));
}

#[test]
fn owner_designates_one_existing_instance_of_the_genesis_lineage() {
    let s = Server::start();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/apps/topics/ui.tsx");
    let entry = source.to_str().unwrap();
    let staging = s.ok(&["create"]);
    let plain = staging["address"].as_str().unwrap();
    let saved = s.ok(&["save", plain, entry, "--first", "--lock", "topics.lock"]);
    let lineage = saved["lineage"].as_str().unwrap();
    let app = s.ok(&["instantiate", plain, lineage]);
    let failure = s.run(
        1,
        &["set-root", plain, app["instance"].as_str().unwrap()],
        4,
    );
    assert!(
        failure["message"]
            .as_str()
            .unwrap()
            .contains("root lineage")
    );
    let created = s.ok(&["create", "--root", lineage]);
    let space = created["address"].as_str().unwrap();
    let root = format!("{space}/~root");
    let missing = s.run(1, &["resolve", &root], 11);
    assert!(
        missing["message"]
            .as_str()
            .unwrap()
            .contains("No root instance")
    );
    s.ok(&["save", space, entry, "--first", "--lock", "topics.lock"]);
    let app = s.ok(&["instantiate", space, lineage]);
    let instance = app["instance"].as_str().unwrap();
    s.run(2, &["set-root", space, instance], 4);
    let selected = s.ok(&["set-root", space, instance]);
    let other = s.ok(&["instantiate", space, lineage]);
    s.run(
        1,
        &["set-root", space, other["instance"].as_str().unwrap()],
        4,
    );
    assert_eq!(
        s.ok(&["replay", selected["client_event_id"].as_str().unwrap()])["status"],
        "committed"
    );
    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    let rebase = |address: &str| address.replace(&host, &s.origin.replace("ws://", "cf://"));
    let alias = s.ok(&["resolve", &rebase(&root)]);
    assert_eq!(alias["address"], rebase(instance));
    s.ok(&["remove", &rebase(space), &rebase(instance)]);
    let space = rebase(space);
    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    let space = space.replace(&host, &s.origin.replace("ws://", "cf://"));
    assert_eq!(
        s.run(1, &["instantiate", &space, lineage, "--root"], 26)["class"],
        "guard"
    );
}

#[test]
fn read_ui_releases_only_the_requested_view_for_nested_templates() {
    for source in [
        "apps/topics/ui",
        "apps/shared-note/main",
        "showcase/battleship/pass-and-play/main",
    ] {
        let s = Server::start();
        let entry =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../../patterns/{source}.tsx"));
        let staging = s.ok(&["create"]);
        let initial = s.ok(&[
            "save",
            staging["address"].as_str().unwrap(),
            entry.to_str().unwrap(),
            "--first",
            "--lock",
            "ui.lock",
        ]);
        let lineage = initial["lineage"].as_str().unwrap();
        let root = s.ok(&["create", "--root", lineage]);
        let space = root["address"].as_str().unwrap();
        let saved = s.ok(&[
            "save",
            space,
            entry.to_str().unwrap(),
            "--first",
            "--lock",
            "ui.lock",
        ]);
        assert_eq!(saved["lineage"], lineage);
        let app = s.ok(&["instantiate", space, lineage, "--root"]);
        let view = format!("{}/%5BUI%5D", app["instance"].as_str().unwrap());
        let read = s.ok(&["read", &view]);
        assert!(!read["edits"].as_array().unwrap().is_empty());
        assert!(read.get("plans").is_none());
    }
}

#[test]
fn the_signed_profile_root_uses_the_installed_release() {
    use commonfabric_core_server::directory::system::PROFILE_ROOT;
    let s = Server::start();
    let lock = &PROFILE_ROOT.compiled.updated_lock;
    fs::write(s.dir.path().join("profile.lock"), lock.to_json().unwrap()).unwrap();
    let space = s.ok(&["create", "--root", &lock.lineage]);
    let space = space["address"].as_str().unwrap();
    let entry =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system/profile/main.tsx");
    s.ok(&[
        "save",
        space,
        entry.to_str().unwrap(),
        "--first",
        "--lock",
        "profile.lock",
    ]);
    let instance = s.ok(&["instantiate", space, &lock.lineage, "--root"]);
    let root = s.ok(&["resolve", &format!("{space}/~root")]);
    assert_eq!(root["target"]["lineage"], lock.lineage);
    assert_eq!(root["address"], instance["instance"]);
    assert_eq!(
        s.ok(&["read", &format!("{space}/~root/mine")])["status"],
        "first"
    );
}

#[test]
fn bundled_home_checks_an_installed_plan_before_resuming() {
    use commonfabric_core_server::directory::system::HOME_ROOT;
    let s = Server::start();
    let lock = &HOME_ROOT.compiled.updated_lock;
    let space = s.ok(&["create", "--home", "--root", &lock.lineage]);
    let base = space["address"].as_str().unwrap();
    write_home_update(s.dir.path());
    fs::write(s.dir.path().join("home.lock"), lock.to_json().unwrap()).unwrap();
    let saved = s.ok(&["save", base, "main.tsx", "--first", "--lock", "home.lock"]);
    assert_ne!(saved["plan_hash"], hex::encode(HOME_ROOT.hash().0));
    let failure = s.run(1, &["home", "create"], 1);
    assert!(
        failure
            .to_string()
            .contains("Installed root differs from the advertised publication"),
        "{failure}"
    );
    assert_eq!(s.ok(&["follows", base])["edits"], json!([]));
}

#[test]
fn bundled_home_follows_the_deployment_and_keeps_owner_choices() {
    use commonfabric_core_server::directory::system::{HOME_ROOT, PROPOSALS};
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    // Restart before installing. An unchanged bundle must still be release one.
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system/home");
    let entry = directory.join("main.tsx");
    let setup = [
        "home",
        "create",
        entry.to_str().unwrap(),
        "--lock",
        "home.lock",
    ];
    let first = s.ok(&setup);
    assert_eq!(first["lineage"], HOME_ROOT.compiled.updated_lock.lineage);
    let base = first["address"].as_str().unwrap();
    let catalog = base.replace(&did(1), &did(9));
    let publisher = hex::encode(SigningKey::from_seed(&[9; 32]).did().digest());
    for pattern in [&*HOME_ROOT, &*PROPOSALS] {
        let lineage = &pattern.compiled.updated_lock.lineage;
        assert_eq!(s.ok(&["wake-followers", &catalog, lineage])["woken"], 1);
    }
    let again = s.ok(&["home", "create"]);
    assert_eq!(again["instance"], first["instance"]);
    assert_eq!(again["proposals"], first["proposals"]);
    let follows = s.ok(&["follows", base]);
    let rows: Vec<_> = follows["edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["op"] == "update")
        .map(|e| &e["fields"])
        .collect();
    // The review follow that installed the first release remains in history.
    assert_eq!(rows.len(), 3);
    let retired = rows.iter().find(|r| r["3"] == false).unwrap();
    assert_eq!(retired["4"], HOME_ROOT.compiled.updated_lock.lineage);
    assert_eq!(retired["8"], 1);
    let rows: Vec<_> = rows.into_iter().filter(|r| r["3"] == true).collect();
    assert_eq!(rows.len(), 2);
    for pattern in [&*HOME_ROOT, &*PROPOSALS] {
        let row = rows
            .iter()
            .find(|r| r["4"] == pattern.compiled.updated_lock.lineage)
            .unwrap();
        assert_eq!(row["3"], true);
        assert_eq!(row["5"], publisher);
        assert_eq!(row["6"], publisher);
        assert_eq!(row["8"], 0);
        assert_eq!(row["9"], "0000000000000000");
        assert_eq!(row["10"], true);
        assert_eq!(row["11"], "0100000000000000");
        assert_eq!(row["17"], "current");
    }
    let lineage = &HOME_ROOT.compiled.updated_lock.lineage;
    assert_eq!(
        s.run(1, &["save", base, setup[2], "--lock", "home.lock"], 26)["class"],
        "guard"
    );
    write_home_update(s.dir.path());
    // The deployment installed the bundled source in its catalog at startup.
    let save = ["save", &catalog, "main.tsx", "--lock", "home.lock"];
    assert_eq!(s.run(9, &save, 26)["revision"], Value::Null);
    let next = s.run(9, &[&save[..], &["--revision", "1"]].concat(), 0);
    assert_ne!(next["plan_hash"], hex::encode(HOME_ROOT.hash().0));
    s.run(9, &["publish", &catalog, lineage, "--offer-source"], 0);
    s.ok(&["wake-followers", &catalog, lineage]);
    let root = s.ok(&["resolve", &format!("{base}/~root")]);
    assert_eq!(root["address"], first["instance"]);
    assert_eq!(root["target"]["plan_hash"], next["plan_hash"]);
    assert_eq!(
        s.ok(&["read", &format!("{base}/~root/spaces")])["status"],
        "first"
    );
    s.ok(&["unfollow", base, lineage]);
    s.ok(&setup);
    let rows = s.ok(&["follows", base]);
    assert!(
        rows["edits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["fields"]["4"] == *lineage && e["fields"]["3"] == false)
    );
    assert!(
        !rows["edits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["fields"]["4"] == *lineage && e["fields"]["3"] == true)
    );
}

/// T-EFFECT-18. A Home that no longer follows the deployment stays on the
/// release it has. The rules of the proposals hold there as well.
#[test]
fn an_earlier_release_of_the_proposals_keeps_their_rules() {
    use commonfabric_core_server::directory::system::{PROPOSALS, PROPOSALS_SOURCE};
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let home = s.ok(&["home", "create"]);
    let base = home["address"].as_str().unwrap();
    let catalog = base.replace(&did(1), &did(9));
    let lock = &PROPOSALS.compiled.updated_lock;
    let lineage = &lock.lineage;
    let source = PROPOSALS_SOURCE.replace("Agent proposals", "Suggestions");
    assert_ne!(source, PROPOSALS_SOURCE);
    fs::write(s.dir.path().join("main.tsx"), source).unwrap();
    fs::write(s.dir.path().join("main.lock"), lock.to_json().unwrap()).unwrap();
    let save = ["save", &catalog, "main.tsx", "--lock", "main.lock"];
    let earlier = s.run(9, &[&save[..], &["--revision", "1"]].concat(), 0);
    s.run(9, &["publish", &catalog, lineage, "--offer-source"], 0);
    s.ok(&["wake-followers", &catalog, lineage]);
    s.ok(&["unfollow", base, lineage]);
    assert_ne!(earlier["plan_hash"], hex::encode(PROPOSALS.hash().0));

    let host = s.origin.replace("ws://", "cf://");
    let deployment = s.database(&catalog);
    drop(s._process);
    let mut dir = s.dir;
    // At startup the server publishes its own plan as the next release. The
    // Home has its own copy of the earlier plan, so it still runs after the
    // deployment has lost the lock, and then the plan. The server then refuses
    // every verb.
    for (n, damage) in [
        "",
        "UPDATE plans SET has_files=0 WHERE hash=?",
        "DELETE FROM plans WHERE hash=?",
    ]
    .into_iter()
    .enumerate()
    {
        if !damage.is_empty() {
            let db = rusqlite::Connection::open(&deployment).unwrap();
            let plan = hex::decode(earlier["plan_hash"].as_str().unwrap()).unwrap();
            assert_eq!(db.execute(damage, [plan]).unwrap(), 1);
        }
        let s = Server::launch(dir, 9);
        let local = |a: &Value| {
            a.as_str()
                .unwrap()
                .replace(&host, &s.origin.replace("ws://", "cf://"))
        };
        let (base, inbox) = (local(&home["address"]), local(&home["proposals"]));
        let description = s.ok(&["describe", &inbox]);
        assert_eq!(description["plan_hash"], earlier["plan_hash"]);
        for export in description["exports"].as_array().unwrap() {
            let decision = ["approve", "reject", "expire"].map(Value::from);
            let decides = n == 0 && decision.contains(&export["name"]);
            assert_eq!(export["needs_person"], decides, "{n}");
        }

        let (expires, link) = ((now() + 50_000).to_string(), format!("link-{n}"));
        s.ok(&[
            "delegation",
            "issue",
            &base,
            &did(2),
            "--acts-for",
            "--expires",
            &expires,
            "--out",
            &link,
        ]);
        let agent = |verb: &str, args: Value, code| {
            let verb = format!("{inbox}/{verb}");
            let args = args.to_string();
            s.run(2, &["call", &verb, &args, "--delegation", &link], code)
        };
        let offer = |delegate: u8| {
            json!({
                "proposalId":"order-1", "target":"bakery", "verb":"order", "args":"{}",
                "summary":"Order", "delegate":did(delegate)
            })
        };
        assert_eq!(agent("propose", offer(3), 4)["class"], "unsupported");
        if n == 0 {
            assert_eq!(agent("propose", offer(2), 0)["status"], "committed");
        } else {
            assert_eq!(agent("propose", offer(2), 4)["class"], "unsupported", "{n}");
        }
        let decision = json!({"proposalId":"order-1","settlement":"receipt"});
        let (class, code) = if n == 0 {
            ("evidence", 27)
        } else {
            ("unsupported", 4)
        };
        assert_eq!(agent("approve", decision.clone(), 4)["class"], class, "{n}");
        // The owner's own call has no gesture.
        let approve = [&format!("{inbox}/approve"), &decision.to_string()];
        let refused = s.run(1, &["call", approve[0], approve[1]], code);
        assert_eq!(refused["class"], class, "{n}");
        drop(s._process);
        dir = s.dir;
    }
}

/// FOLLOW-3. The deployment has versions of Home and Proposals that this
/// server's own cannot replace, because each has another name for a handler.
/// Both stay in use.
#[test]
fn a_server_starts_where_the_updates_of_its_own_patterns_are_refused() {
    use commonfabric_core_server::directory::system::{HOME_ROOT, PROPOSALS};
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let home = s.ok(&["home", "create"]);
    let catalog = home["address"].as_str().unwrap().replace(&did(1), &did(9));
    let mut installed = vec![];
    for (name, pattern, rename, edits) in [
        (
            "home",
            &*HOME_ROOT,
            "handlers:model.ts#setUrl=model.ts#changeUrl",
            [("setUrl", "changeUrl"), ("14px", "13px")],
        ),
        (
            "proposals",
            &*PROPOSALS,
            "handlers:entry#expire=entry#withdraw",
            [
                ("const expire =", "const withdraw ="),
                ("expire: expire(state)", "expire: withdraw(state)"),
            ],
        ),
    ] {
        let dir = s.dir.path().join(name);
        fs::create_dir(&dir).unwrap();
        for (file, text) in &pattern.request.modules {
            let text = edits
                .iter()
                .fold(text.clone(), |t, (from, to)| t.replace(from, to));
            fs::write(dir.join(file), text).unwrap();
        }
        let lock = &pattern.compiled.updated_lock;
        let (entry, locked) = (format!("{name}/main.tsx"), format!("{name}/main.lock"));
        fs::write(s.dir.path().join(&locked), lock.to_json().unwrap()).unwrap();
        let save = ["save", &catalog, &entry, "--lock", &locked, "--update-lock"];
        let changes = ["--revision", "1", "--rename", rename];
        let saved = s.run(9, &[&save[..], &changes].concat(), 0);
        let publish = ["publish", &catalog, &lock.lineage, "--offer-source"];
        s.run(9, &publish, 0);
        s.ok(&["wake-followers", &catalog, &lock.lineage]);
        installed.push(saved["plan_hash"].clone());
    }
    assert_ne!(installed[0], hex::encode(HOME_ROOT.hash().0));

    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let mut dir = s.dir;
    for n in 0..2 {
        let s = Server::launch(dir, 9);
        let refused = json!({"Home":"compile", "Proposals":"compile"});
        let spaces = json!({"waiting":0, "damaged":0});
        assert_eq!(
            s.health(),
            json!({"status":"ready", "spaces":spaces, "refused_updates":refused})
        );
        let local = |a: &Value| {
            let origin = s.origin.replace("ws://", "cf://");
            a.as_str().unwrap().replace(&host, &origin)
        };
        let call = |target: String, args: Value, code| {
            s.run(1, &["call", &target, &args.to_string()], code)
        };
        let root = format!("{}/~root", local(&home["address"]));
        let resolved = s.ok(&["resolve", &root]);
        assert_eq!(resolved["target"]["plan_hash"], installed[0]);
        let id = format!("order-{n}");
        let run = json!({"requestId":id, "space":did(1), "queue":"queue", "status":"pending"});
        call(format!("{root}/announceAgent"), run, 0);
        let runs = s.ok(&["read", &format!("{root}/agentRuns")]).to_string();
        for id in (0..=n).map(|n| format!("order-{n}")) {
            let text: Vec<_> = id.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert!(runs.contains(&hex::encode(text)), "{id} {runs}");
        }

        let inbox = local(&home["proposals"]);
        let described = s.ok(&["describe", &inbox]);
        assert_eq!(described["plan_hash"], installed[1]);
        let offer = json!({
            "proposalId":id, "target":"bakery", "verb":"order", "args":"{}",
            "summary":"Order", "delegate":did(1)
        });
        call(format!("{inbox}/propose"), offer, 0);
        // A decision needs a gesture, which this call does not have.
        let decision = json!({"proposalId":id, "settlement":"receipt"});
        let refused = call(format!("{inbox}/approve"), decision, 27);
        assert_eq!(refused["class"], "evidence");
        drop(s._process);
        dir = s.dir;
    }
}

/// A server in this process, for tests that need what a separate one hides.
struct Local {
    dir: TempDir,
    origin: String,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl Local {
    async fn start(creators: impl IntoIterator<Item = u8>) -> Self {
        use commonfabric_core_server::{
            auth::Auth,
            compile::{CompileConfig, CompileMode},
            directory::CreationPolicy,
            http::serve_directory,
        };

        let dir = tempfile::tempdir().unwrap();
        let public = dir.path().join("public");
        fs::create_dir(&public).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("ws://{}", listener.local_addr().unwrap());
        let (stop, done) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            Auth::new(SigningKey::from_seed(&[9; 32]), Default::default()).unwrap(),
            dir.path().join("spaces"),
            CreationPolicy {
                creators: creators.into_iter().map(|seed| (did(seed), 1)).collect(),
                ..Default::default()
            },
            CompileConfig {
                mode: CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            dir,
            origin,
            stop,
            task,
        }
    }

    fn run(&self, seed: u8, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_cf"))
            .current_dir(self.dir.path())
            .env_remove("CF_KEY_FILE")
            .env("CF_SEED", hex::encode([seed; 32]))
            .env("CF_SERVER", &self.origin)
            .env("CF_DEPLOYMENT", did(9))
            .env("CF_JOURNAL", self.dir.path().join("journal"))
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, seed: u8, args: &[&str]) -> Value {
        let result = self.run(seed, args);
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice(&result.stdout).unwrap()
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bundled_home_without_a_publication_stays_owner_managed() {
    let s = Local::start([1]).await;
    let home = s.ok(1, &["home", "create"]);
    assert_eq!(home["status"], "committed");
    let base = home["address"].as_str().unwrap();
    assert_eq!(s.ok(1, &["follows", base])["edits"], json!([]));
    assert_eq!(s.ok(1, &["home", "setup"])["instance"], home["instance"]);
    s.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn home_setup_accepts_what_the_servers_compiler_makes_of_the_same_source() {
    use commonfabric_core_compiler::{CompileResponse, LockMode, compile_in_process};
    use commonfabric_core_ir::plan::{Constant, ExecutablePlan, Literal};
    use commonfabric_core_server::{
        directory::system::{PROPOSALS, PROPOSALS_SOURCE},
        source::other_compiler,
    };

    fn reword(from: &'static str, to: &'static str) -> impl Fn(&mut ExecutablePlan) {
        move |plan| {
            let before = plan.clone();
            for constant in &mut plan.constants {
                if let Constant::Value {
                    value: Literal::String { value },
                    ..
                } = constant
                    && *value == from.into()
                {
                    *value = to.into();
                }
            }
            assert_ne!(*plan, before);
        }
    }

    let source = r#"import {pattern,type Default,type PatternState,type Principal} from "@commonfabric/pattern-language";
export const Home=pattern((s:PatternState<{owner:Principal;title:Default<string,"">}>)=>({title:s.title,greeting:"hello"}));"#;
    let plan = match compile_in_process(&commonfabric_core_compiler::CompileRequest {
        entry: "home.tsx".into(),
        modules: [("home.tsx".into(), source.into())].into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
        edits: Default::default(),
    }) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => plan,
        other => panic!("{other:?}"),
    };
    let lineage = plan.updated_lock.lineage.as_str();
    let proposals = PROPOSALS.compiled.updated_lock.lineage.as_str();

    let s = Local::start([1, 2, 3, 4]).await;
    let write = |name: &str, text: &str| fs::write(s.dir.path().join(name), text).unwrap();
    let lock = plan.updated_lock.to_json().unwrap();
    write("home.tsx", source);
    other_compiler::select(lineage, "other", reword("hello", "good day"));
    other_compiler::select(proposals, "other", reword("pending", "waiting"));
    let setup = ["home", "create", "home.tsx", "--lock", "home.lock"];
    let installed = |seed: u8, home: &Value| {
        let base = home["address"].as_str().unwrap();
        let root = s.ok(seed, &["resolve", &format!("{base}/~root")]);
        assert_eq!(root["target"]["lineage"], lineage);
        assert_eq!(root["address"], home["instance"]);
        assert_ne!(root["target"]["plan_hash"], hex::encode(plan.plan_hash));
        assert!(home["proposals"].is_string());
    };

    // A first setup, and a second one that finds the finished home.
    let home = s.ok(1, &setup);
    assert_eq!(home["status"], "committed");
    installed(1, &home);
    assert_eq!(
        fs::read_to_string(s.dir.path().join("home.lock")).unwrap(),
        lock
    );
    let again = s.ok(1, &setup);
    assert_eq!(again["status"], "found");
    assert_eq!(again["instance"], home["instance"]);
    assert_eq!(again["proposals"], home["proposals"]);

    // A setup that stopped after it had saved the root.
    let save = |seed: u8, entry: &str, lock: &str| {
        let home = s.ok(seed, &["create", "--home", "--root", lineage]);
        let base = home["address"].as_str().unwrap();
        let args = ["save", base, entry, "--first", "--lock", lock];
        assert_eq!(s.ok(seed, &args)["status"], "committed");
    };
    save(2, "home.tsx", "home.lock");
    installed(2, &s.ok(2, &setup));

    // Other source under the same identities is still refused.
    let refused = |seed: u8, message: &str| {
        let result = s.run(seed, &setup);
        assert!(!result.status.success());
        let text = String::from_utf8([result.stdout, result.stderr].concat()).unwrap();
        assert!(text.contains(message), "{text}");
    };
    fs::create_dir(s.dir.path().join("changed")).unwrap();
    write(
        "changed/home.tsx",
        &source.replace("s.title,", "s.title+\"!\","),
    );
    write("changed/home.lock", &lock);
    save(3, "changed/home.tsx", "changed/home.lock");
    refused(3, "Installed root differs from the local source");

    write(
        "changed/main.tsx",
        &PROPOSALS_SOURCE.replace("Agent proposals", "Proposals"),
    );
    write(
        "changed/main.lock",
        &PROPOSALS.compiled.updated_lock.to_json().unwrap(),
    );
    save(4, "changed/main.tsx", "changed/main.lock");
    refused(
        4,
        "Installed proposals pattern differs from the bundled source",
    );

    other_compiler::clear(lineage);
    other_compiler::clear(proposals);
    s.stop().await;
}

#[test]
fn custom_home_lock_opts_out_of_system_publications() {
    use commonfabric_core_server::directory::system::HOME_ROOT;
    let s = Server::start();
    let mut lock = HOME_ROOT.compiled.updated_lock.clone();
    lock.lineage = hex::encode([42; 32]);
    fs::write(s.dir.path().join("custom.lock"), lock.to_json().unwrap()).unwrap();
    let home = s.ok(&["home", "create", "--lock", "custom.lock"]);
    assert_eq!(home["lineage"], lock.lineage);
    let base = home["address"].as_str().unwrap();
    assert_eq!(s.ok(&["follows", base])["edits"], json!([]));
}

#[test]
fn loom_instance_arguments_use_local_addresses_and_another_spaces_root() {
    let s = Server::start();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system/loom");
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let save = |space: &str, file: &str| {
        s.ok(&["save", space, path.join(file).to_str().unwrap(), "--first"])
    };
    let saved = save(space, "main.tsx");
    let loom = s.ok(&["instantiate", space, saved["lineage"].as_str().unwrap()]);
    let app = loom["instance"].as_str().unwrap();
    let saved = save(space, "note.tsx");
    let lineage = saved["lineage"].as_str().unwrap();
    let local = s.ok(&["instantiate", space, lineage]);
    let note = local["instance"].as_str().unwrap();
    let remote = s.ok(&["create", "--root", lineage]);
    let other = remote["address"].as_str().unwrap();
    let lock = s.dir.path().join("note.lock");
    fs::write(&lock, saved["lock"].as_str().unwrap()).unwrap();
    s.ok(&[
        "save",
        other,
        path.join("note.tsx").to_str().unwrap(),
        "--first",
        "--lock",
        lock.to_str().unwrap(),
    ]);
    let remote = s.ok(&["instantiate", other, lineage, "--root"]);
    let description = s.ok(&["describe", app]);
    let verb = description["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "addPanel")
        .unwrap();
    let ty = &verb["event"]["record"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "piece")
        .unwrap()["type"];
    assert!(ty["instance"].is_u64(), "{ty}");
    let add = format!("{app}/addPanel");
    let short = note.rsplit('/').next().unwrap();
    for (label, piece) in [
        ("Local", note),
        ("Short", short),
        ("Hex", &short[7..]),
        ("Other", remote["instance"].as_str().unwrap()),
        ("Root", other),
    ] {
        s.ok(&[
            "call",
            &add,
            &json!({"label":label,"piece":piece}).to_string(),
        ]);
    }
    let panels = s.ok(&["read", &format!("{app}/panels")]);
    // The record fields in a scalar export are numbered in name order:
    // addedBy, label, mine, open, piece. A foreign instance has a stable
    // handle in the Loom's space even before the viewer may open it.
    let foreign = &scalar(&panels)[3]["4"];
    assert!(foreign.as_str().unwrap().starts_with("cf://"));
    assert_ne!(foreign, note);
    let check = |view: &Value, mine: bool, foreign_open: bool| {
        let rows = scalar(view);
        assert_eq!(rows.as_array().unwrap().len(), 5);
        for (i, label) in ["Local", "Short", "Hex", "Other", "Root"]
            .iter()
            .enumerate()
        {
            assert_eq!(rows[i]["1"], *label);
            assert_eq!(rows[i]["2"], mine);
            assert_eq!(rows[i]["3"], i < 3 || foreign_open);
            if i < 3 {
                assert_eq!(rows[i]["4"], note);
            } else {
                assert_eq!(&rows[i]["4"], foreign);
            }
        }
    };
    check(&panels, true, true);
    s.ok(&["grant", space, &did(2), "reader", "--confirm-stdin"]);
    let read = || s.run(2, &["read", &format!("{app}/panels")], 0);
    check(&read(), false, false);
    s.ok(&["grant", other, &did(2), "reader", "--confirm-stdin"]);
    check(&read(), false, true);
    for piece in ["cfrow1:abc", &format!("{note}/title"), "bad address"] {
        assert_eq!(
            s.run(
                1,
                &[
                    "call",
                    &add,
                    &json!({"label":"Bad","piece":piece}).to_string()
                ],
                2
            )["status"],
            "usage"
        );
    }
}

#[test]
fn loom_accepts_a_panel_without_a_title() {
    let s = Server::start();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system/loom");
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let instantiate = |file: &str, args: &str| {
        let saved = s.ok(&["save", space, path.join(file).to_str().unwrap(), "--first"]);
        s.ok(&[
            "instantiate",
            space,
            saved["lineage"].as_str().unwrap(),
            "--bindings",
            args,
        ])
    };
    let loom = instantiate("main.tsx", "{}");
    let app = loom["instance"].as_str().unwrap();
    let named = instantiate("named.fixture.tsx", r#"{"name":"List"}"#);
    let piece = named["instance"].as_str().unwrap();
    s.ok(&[
        "call",
        &format!("{app}/addPanel"),
        &json!({"label":"Tasks","piece":piece}).to_string(),
    ]);
    let panels = s.ok(&["read", &format!("{app}/panels")]);
    s.ok(&["grant", space, &did(2), "reader", "--confirm-stdin"]);
    let joined = s.run(2, &["read", &format!("{app}/panels")], 0);
    for view in [&panels, &joined] {
        assert_eq!(scalar(view)[0]["1"], "Tasks");
        assert_eq!(scalar(view)[0]["4"], piece);
    }
}

#[test]
fn instantiate_binds_a_user_role_roster() {
    let s = Server::start();
    fs::write(s.dir.path().join("team.tsx"), r#"import {pattern, type PatternState, type Confidential, type Principal, type UserRole} from "@commonfabric/pattern-language";
type State = { team: Principal[]; note: Confidential<string, readonly [UserRole<"team">]> };
export default pattern((s: PatternState<State>) => ({announcement:s.note}));"#).unwrap();
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    let saved = s.ok(&["save", space, "team.tsx", "--first"]);
    let rejected = s.run(
        1,
        &[
            "instantiate",
            space,
            saved["lineage"].as_str().unwrap(),
            "--bindings",
            r#"{"team":[true],"note":"news"}"#,
        ],
        4,
    );
    assert_eq!(rejected["class"], "invalid");
    let bindings = json!({"team":[did(1),did(2)],"note":"news"}).to_string();
    let installed = s.ok(&[
        "instantiate",
        space,
        saved["lineage"].as_str().unwrap(),
        "--bindings",
        &bindings,
    ]);
    let path = format!("{}/announcement", installed["instance"].as_str().unwrap());
    assert_eq!(scalar(&s.ok(&["read", &path])), "news");
}

#[test]
fn regression_home_per_user_call() {
    let s = Server::start();
    fs::write(s.dir.path().join("preference.tsx"), r#"import { type Default, handler, pattern, type PatternState, type PerUser } from "@commonfabric/pattern-language";
type State = { preference: PerUser<Default<string, "">> };
const change = handler<{text:string}, State>(({text}, s) => { s.preference = text; });
export default pattern((s: PatternState<State>) => ({ change: change(s), preference: s.preference }));"#).unwrap();
    let mut apps = vec![];
    for created in [s.ok(&["create"]), s.ok(&["home", "create"])] {
        let space = created["address"].as_str().unwrap();
        let saved = s.ok(&[
            "save",
            space,
            "preference.tsx",
            "--first",
            "--lock",
            "pref.lock",
        ]);
        for _ in 0..2 {
            let instance = s.ok(&["instantiate", space, saved["lineage"].as_str().unwrap()]);
            let app = instance["instance"].as_str().unwrap();
            change(&s, app, "plum");
            apps.push(app.to_owned());
        }
    }
    // Wake the Home root with independent instances that already own rows.
    let host = s.origin.replace("ws://", "cf://");
    drop(s._process);
    let s = Server::launch(s.dir, 9);
    for app in apps {
        let app = app.replace(&host, &s.origin.replace("ws://", "cf://"));
        change(&s, &app, "fig");
    }

    fn change(s: &Server, app: &str, text: &str) {
        let reply = s.ok(&[
            "call",
            &format!("{app}/change"),
            &json!({"text":text}).to_string(),
        ]);
        assert_eq!(reply["status"], "committed");
        assert_eq!(scalar(&s.ok(&["read", &format!("{app}/preference")])), text);
    }
}

#[test]
fn regression_corrupt_space_is_isolated_at_restart() {
    let s = Server::start();
    let broken = s.ok(&["create"]);
    let healthy = s.ok(&["create"]);
    let space = broken["address"].as_str().unwrap();
    let file = s.database(space);
    let host = s.origin.replace("ws://", "cf://");
    s.ok(&["members", space]);
    drop(s._process);
    drop(commonfabric_core_store::binding::Store::open(&file).unwrap());
    fs::write(file, b"corrupt space").unwrap();
    let s = Server::launch(s.dir, 9);
    let local = |address: &str| address.replace(&host, &s.origin.replace("ws://", "cf://"));
    let good = local(healthy["address"].as_str().unwrap());
    s.ok(&["members", &good]);
    // The client repeats its request for as long as its retry policy allows.
    let (result, _) = s.run_with_stderr(1, &["members", &local(space)], 7);
    assert_eq!(result["status"], "busy");
    s.ok(&["members", &good]);
}

#[test]
fn retained_binding_refuses_a_followed_release_on_a_branch() {
    use commonfabric_core_ir::{
        identity::Id,
        plan::{PlanHash, RefKind, TypeDef, decode_executable},
    };
    use commonfabric_core_store::{
        binding::Store,
        instances::{Binding, Instance, InstanceSource, Source},
        space::AdminChange,
    };
    let s = Server::configured(9, json!({"operators":[did(1)]}));
    let publisher = s.ok(&["create"]);
    let source = publisher["address"].as_str().unwrap();
    let list = MAIN
        .replace("./api", "@commonfabric/pattern-language")
        .replace("pattern,handler", "pattern,handler,UI")
        .replace(
            "count:s.items.length",
            "count:s.items.length,[UI]:<span>List</span>",
        );
    fs::write(s.dir.path().join("main.tsx"), &list).unwrap();
    let first = s.ok(&["save", source, "main.tsx", "--first"]);
    fs::write(s.dir.path().join("lock"), first["lock"].as_str().unwrap()).unwrap();
    let lineage = first["lineage"].as_str().unwrap();
    s.ok(&["publish", source, lineage, "--audience", "everyone"]);
    let created = s.ok(&["create"]);
    let space = created["address"].as_str().unwrap();
    s.ok(&[
        "follow",
        space,
        lineage,
        "--source",
        source,
        "--publisher",
        &did(1),
        "--mode",
        "review",
        "--hold-ms",
        "0",
    ]);
    s.ok(&["apply", space, lineage, "1"]);
    s.ok(&["instantiate", space, lineage]);
    let position = newest_position(&s, space);
    fs::write(
        s.dir.path().join("reader.ts"),
        r#"
import {pattern,type PatternState,type InstanceRef} from '@commonfabric/pattern-language';
interface List {count:number}
export const Reader=pattern((s:PatternState<{list:InstanceRef<List>}>)=>({size:s.list.count}));
"#,
    )
    .unwrap();
    let saved = s.ok(&["save", space, "reader.ts", "--first"]);
    fs::write(
        s.dir.path().join("main.tsx"),
        list.replace("count:s.items.length", "count:s.items.length > 0"),
    )
    .unwrap();
    let second = s.ok(&[
        "save",
        source,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
        "--revision",
        "1",
    ]);
    assert_ne!(first["plan_hash"], second["plan_hash"]);
    s.ok(&["publish", source, lineage, "--base", "1"]);
    let path = s.database(space);
    let origin = s.origin.replace("ws://", "cf://");
    drop(s._process);
    // The CLI accepts scalar and array bindings. Install the instance handle
    // with both endpoints pinned before reopening the directory.
    let bound_at = {
        let mut store = Store::open(path).unwrap();
        let batch = store.read(|s| Ok(s.image_positions()?.batch)).unwrap();
        let (actor, provider) = store
            .admin_changes(0)
            .unwrap()
            .into_iter()
            .find_map(|(_, actor, change)| match change {
                AdminChange::Instantiate { id, .. } => Some((actor, id)),
                _ => None,
            })
            .unwrap();
        let hash = PlanHash(
            hex::decode(saved["plan_hash"].as_str().unwrap())
                .unwrap()
                .try_into()
                .unwrap(),
        );
        let (bytes, target) = store
            .read(|db| {
                Ok((
                    db.plan_bytes(hash)?.unwrap(),
                    db.instance(Id::from_bytes(provider))?.unwrap(),
                ))
            })
            .unwrap();
        let reader = decode_executable(&bytes).unwrap();
        let (input, interface) = reader
            .inputs
            .iter()
            .find_map(|(&input, slot)| match reader.types[slot.ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } => Some((input, interface)),
                _ => None,
            })
            .unwrap();
        let instance = Instance {
            id: Id::from_bytes([71; 32]),
            lineage: reader.header.lineage,
            owner: None,
            plan: hash,
        };
        let binding = Binding {
            source: Source::Instance(InstanceSource {
                instance: provider,
                provider: target.plan.0,
                consumer: hash.0,
                input: input.0,
                interface: interface.0,
                label: 0,
            }),
            fields: Default::default(),
            allow_skip: false,
        };
        store
            .write(|w| {
                w.create_instance(instance, &[(input, binding)].into())?;
                w.record_admin(
                    batch,
                    actor,
                    AdminChange::Instantiate {
                        id: *instance.id.as_bytes(),
                        lineage: instance.lineage.0,
                        root: false,
                        delegate: None,
                    },
                )
            })
            .unwrap();
        batch.to_string()
    };
    let s = Server::launch(s.dir, 9);
    let local = |address: &str| address.replace(&origin, &s.origin.replace("ws://", "cf://"));
    let space = local(space);
    assert_eq!(
        s.run(1, &["wake-followers", &local(source), lineage], 15)["states"],
        json!({"staged":1})
    );
    let unbound = s.ok(&["branch", &space, &position]);
    s.ok(&[
        "apply",
        &space,
        lineage,
        "2",
        "--branch",
        &unbound["branch"].to_string(),
    ]);
    let branch = s.ok(&["branch", &space, &bound_at]);
    let id = branch["branch"].to_string();
    let read = || s.ok(&["read", &format!("{space}/~space/lineages"), "--branch", &id]);
    let before = read();
    assert!(
        before
            .to_string()
            .contains(first["plan_hash"].as_str().unwrap())
    );
    assert_eq!(
        s.run(1, &["apply", &space, lineage, "2", "--branch", &id], 26)["class"],
        "guard"
    );
    assert_eq!(read()["edits"], before["edits"]);
}

/// Lists a space in the home, as the shell does after `create`.
fn list_in_home(s: &Server, home: &str, space: &str) {
    let instance = s.ok(&["resolve", &format!("{space}/~space")])["address"].clone();
    let joined = s.ok(&[
        "call",
        &format!("{home}/~root/join"),
        &json!({
            "did": space.rsplit('/').next().unwrap(),
            "instance": instance,
            "invitationId": "",
            "needsSecret": false,
        })
        .to_string(),
    ]);
    let entry = field(&s.ok(&["read", &format!("{space}/~space/me")]), "3");
    s.ok(&[
        "call",
        &format!("{home}/~root/recordSpace"),
        &json!({"membershipId": entry, "role": "owner", "run": joined["minted"][0]}).to_string(),
    ]);
}

#[test]
fn t_space_9_retirement_deletes_only_what_nobody_else_reads() {
    let s = Server::start();
    let home = s.ok(&["home", "setup"])["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let create = || s.ok(&["create"])["address"].as_str().unwrap().to_owned();
    let (private, demoted, unlisted) = (create(), create(), create());
    let (published, saved) = release_fixture(&s);
    let lineage = saved["lineage"].as_str().unwrap();
    s.ok(&["publish", &published, lineage, "--audience", "everyone"]);
    s.ok(&["grant", &demoted, &did(2), "owner", "--confirm-stdin"]);
    s.run(
        2,
        &["grant", &demoted, &did(1), "reader", "--confirm-stdin"],
        0,
    );
    for space in [&private, &demoted, &published] {
        list_in_home(&s, &home, space);
    }
    // A sender in a home only delivers to its person, so it keeps nothing.
    s.ok(&["grant", &home, &did(3), "sender", "--confirm-stdin"]);
    // A profile on another server is named and kept.
    let instance = s.ok(&["instantiate", &published, lineage])["instance"].clone();
    let elsewhere = format!(
        "cf://elsewhere.example/{}",
        private.rsplit('/').next().unwrap()
    );
    s.ok(&[
        "call",
        &format!("{home}/~root/addProfile"),
        &json!({"root": format!("{elsewhere}/~root"), "target": instance}).to_string(),
    ]);

    s.run(1, &["id", "retire", "--confirm", &did(2)], 2);
    // A session with a scope would read the spaces outside it as missing.
    let bounded = json!({"spaces": [home.rsplit('/').next().unwrap()]}).to_string();
    s.run(
        1,
        &["id", "retire", "--confirm", &did(1), "--scope", &bounded],
        2,
    );
    s.ok(&["members", &private]);
    s.ok(&["members", &home]);

    s.run(1, &["identity", "retire", "--confirm", &did(1)], 27);
    s.ok(&["members", &private]);
    let (retired, stderr) = s.run_with_confirmations(
        1,
        &[
            "identity",
            "retire",
            "--confirm",
            &did(1),
            "--confirm-stdin",
        ],
        0,
        3,
    );
    assert_eq!(stderr.matches("Type yes").count(), 3);
    assert_eq!(
        retired,
        json!({
            "status": "retired",
            "deleted": [private, home],
            "kept": [
                {"space": demoted, "reason": "not-owner"},
                {"space": published, "reason": "read-by-others"},
                {"space": elsewhere, "reason": "elsewhere"},
            ],
            "missing": [],
        })
    );
    s.run(1, &["members", &private], 11);
    s.run(1, &["members", &home], 11);
    s.run(2, &["members", &demoted], 0);
    s.ok(&["publications", &published]);
    s.ok(&["members", &unlisted]);
    assert_eq!(
        s.ok(&["id", "retire", "--confirm", &did(1)]),
        json!({"status": "retired", "deleted": [], "kept": [], "missing": [home]})
    );
}
