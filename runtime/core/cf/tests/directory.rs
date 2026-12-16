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
    deployment: String,
}

fn did(n: u8) -> String {
    SigningKey::from_seed(&[n; 32]).did().to_string()
}

fn binary() -> &'static Path {
    static SERVER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    SERVER.get_or_init(build_server)
}

fn build_server() -> PathBuf {
    let dir = Path::new(env!("CARGO_BIN_EXE_cf")).parent().unwrap();
    let mut build = Command::new(env!("CARGO"));
    build.args([
        "build",
        "--locked",
        "-p",
        "commonfabric-core-server",
        "-p",
        "commonfabric-core-compiler",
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

    fn try_with_mode(deployment: u8, policy: Value, mode: &str) -> Result<Self, String> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("public")).unwrap();
        fs::write(root.join("seed"), [deployment; 32]).unwrap();
        fs::create_dir(root.join("spaces")).unwrap();
        fs::write(root.join("spaces/follow.json"), policy.to_string()).unwrap();
        let creation = json!({
            "creators": { did(1): 4 },
            "sender_role": true, "invitation_lifetime_ms": 120000, "invitation_by_secret": true
        });
        fs::write(root.join("creation.json"), creation.to_string()).unwrap();
        let config = json!({
            "listen": "127.0.0.1:0", "static_dir": root.join("public"),
            "data_dir": root, "server": did(deployment)
        });
        fs::write(root.join("config.json"), config.to_string()).unwrap();
        Self::try_launch_mode(dir, deployment, mode)
    }
    fn launch(dir: TempDir, deployment: u8) -> Self {
        Self::launch_mode(dir, deployment, "in-process")
    }

    fn launch_mode(dir: TempDir, deployment: u8, mode: &str) -> Self {
        Self::try_launch_mode(dir, deployment, mode).unwrap_or_else(|message| panic!("{message}"))
    }

    fn try_launch_mode(dir: TempDir, deployment: u8, mode: &str) -> Result<Self, String> {
        let root = dir.path();
        let process = Process(
            Command::new(binary())
                .args(["--compile-mode", mode])
                .arg(root.join("config.json"))
                .env_remove("CF_AUTHORITY")
                .env("TOKIO_WORKER_THREADS", "2")
                .env("CF_SIGNING_SEED_FILE", root.join("seed"))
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
        let Some(addr) = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
        else {
            return Err(format!("Server startup {:?}: {line}", process.0.try_wait()));
        };
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::stderr());
        });
        Ok(Self {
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
        let directory = patterns.join("system/home");
        for file in ["main.tsx", "model.ts"] {
            fs::copy(directory.join(file), s.dir.path().join(file)).unwrap();
        }
        let cards = fs::read_to_string(directory.join("cards.tsx")).unwrap();
        fs::write(
            s.dir.path().join("cards.tsx"),
            cards.replace("14px", "15px"),
        )
        .unwrap();
        let branch = s.ok(&["branch", home, &saved["receipt"]["position"].to_string()]);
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
type Person = {name:string; profile:Default<string,"">};
type State = {people:Default<Person[],[]>};
export const Poll = pattern((s:PatternState<State>)=>({count:s.people.length}));
"#;
    let s = Server::start();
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
        fs::write(&entry, V1.replace("profile", "principal")).unwrap();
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
            let result = s.ok(&[args.as_slice(), &[flag, &edit]].concat());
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
            if flag == "--rename" {
                assert_eq!(new, old);
            } else {
                assert_ne!(new, old);
                assert_eq!(fields["retired"], json!([old]));
            }
        }
    }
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
    s.ok(&[&issue[..], &["--no-expiry"]].concat());
    let bytes = fs::read(path).unwrap();
    let control = Delegation::decode(&bytes).unwrap();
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

/// RULING-PENDING(LABEL-97). Inspect a real server commit after restart
/// with authenticated root facts supplied by the test host.
fn check_trust(s: &Server, space: &str, old: &Value, new: &Value) {
    use commonfabric_core_store::{binding::Store, space::follow::succession::*};
    let store = Store::open(s.database(space)).unwrap();
    let decode = |v: &Value| -> [u8; 32] {
        hex::decode(v.as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap()
    };
    let owner = OwnerStatement {
        issuer: SigningKey::from_seed(&[2; 32]).did().digest(),
        space: space
            .rsplit('/')
            .next()
            .unwrap()
            .parse::<commonfabric_core_identity::MlDsa65Did>()
            .unwrap()
            .digest(),
    };
    let publisher = SigningKey::from_seed(&[1; 32]).did().digest();
    let delegates = [publisher];
    let mut root = PlanStatement {
        lineage: decode(&old["lineage"]),
        endorsement: Endorsement {
            plan_hash: decode(&old["plan_hash"]),
            issuer: owner.issuer,
            succession_signers: &[],
            revoked: false,
        },
    };
    let matches = |root: &PlanStatement<'_>, authority, enabled| {
        // RULING-PENDING(LABEL-97). Never infer opt-in from a signed map.
        store
            .matches_release_statement(
                root,
                authority,
                decode(&new["lineage"]),
                SuccessionSettings {
                    successor_trust: enabled,
                },
            )
            .unwrap()
    };
    assert!(!matches(&root, Some(owner), false));
    assert!(!matches(&root, None, true));
    assert!(!matches(
        &root,
        Some(OwnerStatement {
            space: [0; 32],
            ..owner
        }),
        true
    ));
    assert!(matches(&root, Some(owner), true));
    root.endorsement.issuer = [55; 32];
    assert!(!matches(&root, Some(owner), true));
    root.endorsement.succession_signers = &delegates;
    assert!(!matches(&root, None, false));
    assert!(matches(&root, None, true));
    root.endorsement.revoked = true;
    assert!(!matches(&root, None, true));
    root.lineage = decode(&new["lineage"]);
    root.endorsement.plan_hash = decode(&new["plan_hash"]);
    assert!(!matches(&root, None, false));
    root.endorsement.revoked = false;
    assert!(matches(&root, None, false));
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
    let started = s.ok(&[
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
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 1);
    let view = s.ok(&["follows", space]);
    assert_eq!(field(&view, "17"), "staged");
    let staged_difference = field(&view, "19");
    assert!(staged_difference.is_string());
    assert_eq!(
        s.ok(&["read", &format!("{space}/~space/lineages")])["rows"],
        json!([])
    );
    let branch = s.ok(&["branch", space, &started["position"].to_string()]);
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
    s.ok(&["wake-followers", &source, lineage]);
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
    s.ok(&["wake-followers", &source, lineage]);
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
    s.ok(&["wake-followers", &source, lineage]);
    assert!(
        s.ok(&["follows", space])["edits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["fields"]["17"] == "suspended" && e["fields"]["3"] == true)
    );
    s._process.0.kill().unwrap();
    s._process.0.wait().unwrap();
    check_trust(&s, space, &saved, &other);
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
    assert_eq!(s.ok(&["wake-followers", &source, lineage])["woken"], 1);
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
    // Send the raw calls so the client-side prohibition on signing as
    // an agent cannot stand in for the server's decision.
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
            4,
        );
        assert_eq!(refusal["class"], "policy");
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
    s.ok(&["wake-followers", &source, lineage]);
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
    check_trust(&s, space, &saved, &next);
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

#[test]
fn unified_server_installs_a_live_root_and_bounds_each_creator() {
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
    let process = Process(
        Command::new(binary)
            .arg("serve")
            .arg(root)
            .env("CF_LISTEN", "127.0.0.1:0")
            .env("CF_COMPILE_MODE", "isolated")
            .env_remove("CF_AUTHORITY")
            .env_remove("CF_SIGNING_SEED_FILE")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let s = Server::listening(process, dir, deployment);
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
    for file in ["main.tsx", "model.ts", "cards.tsx"] {
        let text = fs::read_to_string(directory.join(file)).unwrap();
        fs::write(s.dir.path().join(file), text.replace("14px", "15px")).unwrap();
    }
    let next = s.run(9, &["save", &catalog, "main.tsx", "--lock", "home.lock"], 0);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bundled_home_without_a_publication_stays_owner_managed() {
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
            creators: [(did(1), 1)].into(),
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
    let call = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_cf"))
            .current_dir(dir.path())
            .env_remove("CF_KEY_FILE")
            .env("CF_SEED", hex::encode([1; 32]))
            .env("CF_SERVER", &origin)
            .env("CF_DEPLOYMENT", did(9))
            .env("CF_JOURNAL", dir.path().join("journal"))
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let home = call(&["home", "create"]);
    assert_eq!(home["status"], "committed");
    let base = home["address"].as_str().unwrap();
    assert_eq!(call(&["follows", base])["edits"], json!([]));
    assert_eq!(call(&["home", "setup"])["instance"], home["instance"]);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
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
