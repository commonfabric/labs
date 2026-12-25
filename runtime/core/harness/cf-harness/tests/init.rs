//! The path from an empty home to a first turn: `config init`, a credential,
//! and `run` (RUN-21, T-RUN-16).

#![cfg(not(target_arch = "wasm32"))]

use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::Arc,
};

use commonfabric_core_identity::{Delegation, Kind, Scope, SigningKey};
use harness_kit::{
    gateway::{Gateway, Script},
    http::{Bind, Reply, Request, Response, Server},
    names::NameTable,
    sign_in::tokens,
    temp::TempDir,
};
use harness_records::{Profile, ProfileSet};
use serde_json::{Value, json};

const KEY: &str = "a-made-up-key-of-the-first-run";

/// A user's own directory with no harness home in it.
struct User {
    root: TempDir,
}

impl User {
    fn new() -> Self {
        let root = TempDir::new("init").unwrap();
        Self { root }
    }

    fn home(&self) -> PathBuf {
        self.root.path().join(".cf-harness")
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cf-harness"));
        command
            .args(arguments)
            .env_clear()
            .env("HOME", self.root.path());
        // An instrumented binary writes its coverage there.
        if let Some(file) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", file);
        }
        command
    }

    fn output(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    /// Runs `config init` for the model `gpt-kit` with `arguments`.
    fn init(&self, arguments: &[&str]) -> Output {
        self.output(&[&["config", "init", "--model", "gpt-kit"], arguments].concat())
    }

    fn done(&self, arguments: &[&str]) -> String {
        let output = self.output(arguments);
        assert!(output.status.success(), "{}", text(&output.stderr));
        text(&output.stdout)
    }

    fn store_key(&self, gateway: &str) {
        let mut child = self
            .command(&["auth", "key", gateway])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(KEY.as_bytes()).unwrap();
        drop(input);
        assert!(child.wait().unwrap().success());
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.home().join(name)).unwrap()
    }

    fn profile(&self, name: &str) -> Profile {
        let set: ProfileSet = serde_json::from_str(&self.file("profiles.json")).unwrap();
        set.profiles[&name.into()].clone()
    }

    /// Asserts that the home has neither file.
    fn wrote_nothing(&self) {
        for name in ["configuration.json", "profiles.json"] {
            assert!(!self.home().join(name).exists(), "{name}");
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

/// The label of what each of `people` may read.
fn readable(people: &[u8]) -> Value {
    use commonfabric_core_kernel::{Atom, Label};
    let clauses = people
        .iter()
        .map(|&n| vec![Atom::User(key(n).did().to_string())]);
    json!(harness_records::Label(Label {
        confidentiality: clauses.collect(),
        ..Default::default()
    }))
}

/// A gateway that answers one request with "Hello.".
fn gateway(format: &str) -> Gateway {
    let script: Script = serde_json::from_value(json!({
        "format": format,
        "steps": [{ "respond": { "message": { "text": "Hello." } } }],
    }))
    .unwrap();
    Gateway::start(script, NameTable::same()).unwrap()
}

/// Asserts that the gateway answered one request, and returns the value of
/// its header `authorization`.
fn authorization(gateway: &Gateway) -> Option<String> {
    assert_eq!(gateway.problems(), Vec::<String>::new());
    let recorded = gateway.recorded();
    assert_eq!(recorded.len(), 1);
    recorded[0]
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.clone())
}

#[test]
fn t_run_16_an_empty_home_reaches_a_first_turn_with_a_stored_key() {
    for format in ["responses", "chat-completions"] {
        let user = User::new();
        let gateway = gateway(format);
        let url = gateway.url();
        let made = user.init(&[
            "--adapter",
            "openai-compatible",
            "--format",
            format,
            "--address",
            &url,
        ]);
        assert!(made.status.success(), "{}", text(&made.stderr));
        let said = text(&made.stdout);
        assert!(said.contains("cf-harness auth key main <"), "{said}");
        assert!(said.contains("cf-harness run --profile main "), "{said}");
        assert_eq!(
            user.done(&["config", "check"]),
            "1 gateways, 0 surfaces, and 1 profiles can be used.\n"
        );

        user.store_key("main");
        let run = ["run", "--profile", "main", "Say hello."];
        assert_eq!(user.done(&run), "Hello.\n");
        assert_eq!(authorization(&gateway), Some(format!("Bearer {KEY}")));
        for name in ["configuration.json", "profiles.json"] {
            assert!(!user.file(name).contains(KEY));
            let file = std::fs::metadata(user.home().join(name)).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
        }
    }
}

#[test]
fn t_run_16_an_empty_home_reaches_a_first_turn_with_a_sign_in() {
    let user = User::new();
    let gateway = gateway("codex-responses");
    let issuer = Server::start(
        Bind::Loopback,
        Arc::new(|request: Request| {
            let body = match request.target.as_str() {
                "/api/accounts/deviceauth/usercode" => json!({
                    "device_auth_id": "made-up-device", "user_code": "ABCD-1234", "interval": "1" }),
                "/api/accounts/deviceauth/token" => json!({
                    "authorization_code": "made-up-grant", "code_verifier": "made-up-verifier" }),
                _ => tokens("made-up-account", "first", 3600),
            };
            Reply::Respond(Response::json(200, &body))
        }),
    )
    .unwrap();
    let made = user.init(&[
        "--adapter",
        "codex",
        "--address",
        &gateway.url(),
        "--sign-in-address",
        &issuer.address().url().unwrap(),
        "--client-id",
        "app_made_up",
    ]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    let said = text(&made.stdout);
    assert!(said.contains("cf-harness auth login main\n"), "{said}");
    user.done(&["config", "check"]);
    user.done(&["auth", "login", "main", "--device"]);
    let run = ["run", "--profile", "main", "Say hello."];
    assert_eq!(user.done(&run), "Hello.\n");
    assert!(authorization(&gateway).unwrap().starts_with("Bearer "));
}

#[test]
fn run_21_a_key_in_a_variable_and_a_gateway_with_none_need_no_stored_credential() {
    let user = User::new();
    let address = "http://127.0.0.1:1";
    let common = [
        "--adapter",
        "openai-compatible",
        "--format",
        "responses",
        "--address",
        address,
    ];
    let made = user.init(&[&common[..], &["--key-variable", "MODEL_KEY"]].concat());
    assert!(text(&made.stdout).contains("Set the variable MODEL_KEY"));
    assert!(
        user.done(&["whoami"])
            .contains("in the variable `MODEL_KEY`")
    );

    // The commands it prints name a home that the command line named.
    let user = User::new();
    let home = user.root.path().join("ada's home");
    let gateway = gateway("responses");
    let url = gateway.url();
    let made = user.init(&[
        "--adapter",
        "openai-compatible",
        "--format",
        "responses",
        "--address",
        &url,
        "--no-key",
        "--gateway",
        "local",
        "--profile",
        "first",
        "--home",
        home.to_str().unwrap(),
    ]);
    let said = text(&made.stdout);
    assert!(!said.contains(" auth "), "{said}");
    let run = said.lines().last().unwrap().trim();
    let binary = env!("CARGO_BIN_EXE_cf-harness");
    let ran = Command::new("/bin/sh")
        .args(["-c", &run.replacen("cf-harness", "\"$0\"", 1), binary])
        .env_clear()
        .output()
        .unwrap();
    assert_eq!(text(&ran.stdout), "Hello.\n", "{}", text(&ran.stderr));
    assert_eq!(authorization(&gateway), None);
    assert!(!user.home().exists());
}

#[test]
fn run_21_config_init_leaves_each_file_that_exists_and_writes_no_other() {
    let arguments = [
        "--adapter",
        "openai-compatible",
        "--format",
        "responses",
        "--address",
        "https://gateway.example",
    ];
    for name in ["configuration.json", "profiles.json"] {
        let user = User::new();
        assert!(user.init(&arguments).status.success());
        let other = match name {
            "profiles.json" => "configuration.json",
            _ => "profiles.json",
        };
        std::fs::remove_file(user.home().join(other)).unwrap();
        // The file is left alone whatever it holds.
        std::fs::write(user.home().join(name), "ada's own").unwrap();
        let refused = user.init(&arguments);
        assert_eq!(refused.status.code(), Some(1));
        assert!(text(&refused.stderr).contains(name));
        assert!(refused.stdout.is_empty());
        assert_eq!(user.file(name), "ada's own");
        assert!(!user.home().join(other).exists());
    }

    // A link that leads nowhere is a file of the person's too.
    let user = User::new();
    user.done(&["config", "path"]);
    let target = user.root.path().join("elsewhere.json");
    std::os::unix::fs::symlink(&target, user.home().join("configuration.json")).unwrap();
    assert_eq!(user.init(&arguments).status.code(), Some(1));
    user.wrote_nothing();
    assert!(!target.exists());
}

#[test]
fn run_21_arguments_that_make_no_usable_file_are_refused_before_one_is_written() {
    let user = User::new();
    let compatible = [
        "--adapter",
        "openai-compatible",
        "--address",
        "https://gateway.example",
    ];
    let responses = [&compatible[..], &["--format", "responses"]].concat();
    let codex = ["--adapter", "codex", "--address", "https://codex.example"];
    for (arguments, said) in [
        (compatible.to_vec(), "`--format`"),
        (
            [&responses[..], &["--no-key", "--owner", "ada"]].concat(),
            "takes one of",
        ),
        (
            [&responses[..], &["--client-id", "app"]].concat(),
            "`codex`",
        ),
        (
            [&responses[..], &["--profile", "--x"]].concat(),
            "name of the profile",
        ),
        (
            [&responses[..], &["--gateway", "a b"]].concat(),
            "name of the gateway",
        ),
        (codex.to_vec(), "`--sign-in-address`"),
        (
            [&codex[..], &["--format", "responses"]].concat(),
            "`codex-responses`",
        ),
        (
            vec!["--adapter", "other", "--address", "https://a.example"],
            "`--adapter`",
        ),
        (vec!["--adapter", "codex"], "`--address`"),
        (
            vec![
                "--adapter",
                "openai-compatible",
                "--format",
                "responses",
                "--address",
                "http://a.example",
            ],
            "plaintext",
        ),
    ] {
        let refused = user.init(&arguments);
        assert_eq!(refused.status.code(), Some(2), "{arguments:?}");
        let first = text(&refused.stderr);
        let first = first.lines().next().unwrap();
        assert!(first.contains(said), "{arguments:?}: {first}");
        user.wrote_nothing();
    }
    // The key itself, given where its variable's name belongs, is not shown.
    let key = "sk-made-up-key";
    let refused = user.init(&[&responses[..], &["--key-variable", key]].concat());
    assert_eq!(refused.status.code(), Some(2));
    assert!(!text(&refused.stderr).contains(key));
    user.wrote_nothing();

    assert_eq!(
        user.output(&["config", "check", "--model", "m"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn run_21_the_starter_profile_is_bounded_and_names_the_person_of_a_fabric_entry() {
    let user = User::new();
    let file = user.root.path().join("agent-provider.json");
    let link = user.root.path().join("agent.link");
    let write = |value: &Value| std::fs::write(&file, value.to_string()).unwrap();
    let mut entry = json!({
        "name": "fabric", "trust": "mediator", "mediator": "server", "required": true,
        "tools": ["fabric_describe", "fabric_read", "fabric_call"],
        "source": { "built_in": { "provider": "fabric", "settings": {
            "target": "cf://127.0.0.1:8090/did:key:z6MkAda/~root",
            "deployment": "did:key:z6MkServer",
            "identity": "/home/ada/.cf/agent.key",
            "delegation": [&link],
            "journal": "/home/ada/.cf/agent-journal",
        } } },
    });
    let init = || {
        user.init(&[
            "--adapter",
            "openai-compatible",
            "--format",
            "responses",
            "--address",
            "https://gateway.example",
            "--fabric",
            file.to_str().unwrap(),
        ])
    };
    let refused = |said: &str| {
        let refused = init();
        assert_eq!(refused.status.code(), Some(2));
        let error = text(&refused.stderr);
        assert!(error.contains(said), "{error}");
        assert!(!error.contains("a-made-up-secret"), "{error}");
        user.wrote_nothing();
    };

    refused("There is no file");
    let mut endpoint = entry.clone();
    endpoint["source"] = json!({ "tool_endpoint": {
        "connect": { "loopback": "127.0.0.1:1" }, "secret": { "value": "a-made-up-secret" } } });
    write(&endpoint);
    refused("no entry of the built-in provider `fabric`");
    entry["source"]["built_in"]["settings"]["secret"] = json!("a-made-up-secret");
    write(&entry);
    refused("Invalid Fabric provider settings");

    let settings = entry["source"]["built_in"]["settings"].as_object_mut();
    settings.unwrap().remove("secret");
    write(&entry);
    refused("agent.link");
    let delegation = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        0,
        Some(1),
    );
    std::fs::write(&link, delegation.unwrap().encode().unwrap()).unwrap();
    let made = init();
    assert!(made.status.success(), "{}", text(&made.stderr));
    let person = key(1).did().to_string();
    let said = text(&made.stdout);
    assert!(
        said.contains(&format!("admits what {person} can read")),
        "{said}"
    );
    user.done(&["config", "check"]);

    let profile = user.profile("main");
    assert_eq!(
        serde_json::to_value(&profile.providers).unwrap(),
        json!([entry])
    );
    let service = || {
        let file: Value = serde_json::from_str(&user.file("configuration.json")).unwrap();
        file["gateways"]["main"]["service"].clone()
    };
    assert_eq!(json!(profile.ceiling), readable(&[1]));
    assert_eq!(service(), readable(&[1]));
    assert_eq!(
        serde_json::to_value(profile.enforcement).unwrap(),
        "enforce-strict"
    );
    assert_eq!(
        serde_json::to_value(&profile.network).unwrap(),
        json!({ "posture": "none" })
    );
    assert!(profile.mounts.is_empty() && profile.child_profiles.is_empty());
    assert_eq!(profile.model.model, "gpt-kit");

    // Files with public labels are brought up to date by a command.
    let set = |name: &str, pointer: &str| {
        let mut json: Value = serde_json::from_str(&user.file(name)).unwrap();
        *json.pointer_mut(pointer).unwrap() = readable(&[]);
        std::fs::write(user.home().join(name), json.to_string()).unwrap();
        json
    };
    let earlier = set("configuration.json", "/gateways/main/service");
    let public = user.file("configuration.json");
    set("profiles.json", "/profiles/main/ceiling");
    let said = user.done(&["config", "person"]);
    assert!(
        said.contains(&person) && said.contains("model provider"),
        "{said}"
    );
    assert_eq!(user.profile("main"), profile);
    assert_eq!(service(), readable(&[1]));
    let mut now: Value = serde_json::from_str(&user.file("configuration.json")).unwrap();
    now["gateways"]["main"]["service"] = earlier["gateways"]["main"]["service"].clone();
    assert_eq!(now, earlier);
    user.done(&["config", "check"]);
    assert!(user.done(&["config", "person"]).contains("already name"));

    // A gateway that serves another person keeps them and admits this one.
    let mut shared: Value = serde_json::from_str(&public).unwrap();
    shared["gateways"]["main"]["service"] = readable(&[3]);
    std::fs::write(user.home().join("configuration.json"), shared.to_string()).unwrap();
    user.done(&["config", "person"]);
    assert_eq!(service(), readable(&[3, 1]));
    assert!(user.done(&["config", "person"]).contains("already name"));
    for arguments in [
        &["config", "person", "--profile", "other"][..],
        &["config", "person", "--model", "m"],
    ] {
        assert!(!user.output(arguments).status.success(), "{arguments:?}");
    }
}

#[test]
fn run_21_a_profile_without_a_fabric_entry_is_public_and_names_no_person() {
    let user = User::new();
    let made = user.init(&[
        "--adapter",
        "openai-compatible",
        "--format",
        "responses",
        "--address",
        "https://gateway.example",
    ]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    assert!(user.profile("main").ceiling.is_public());
    let refused = user.output(&["config", "person"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(text(&refused.stderr).contains("works for 0 people"));
    assert!(user.profile("main").ceiling.is_public());
}
