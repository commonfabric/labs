//! Runs `cf serve` as an operator does, with the files that `cf init` writes and
//! an entry for each service. No test opens a store or gives a person, a space or
//! a pattern a permission for a service.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::Duration,
};

use commonfabric_core_identity::SigningKey;
use serde_json::{Value, json};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(120);

/// A stock pattern that shows a model's answer to the last question.
const LLM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../patterns/examples/llm/main.tsx"
);

/// Asks a model about a note that only its writer may read, and about a title.
const NOTE: &str = r#"import { generateText, handler, pattern, type Confidential, type CurrentPrincipal, type Default, type PatternState } from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface State { note: Private<Default<string, "">>; title: Default<string, ""> }
const write = handler<{ text: string }, State>(({ text }, s) => { s.note = text; });
const name = handler<{ text: string }, State>(({ text }, s) => { s.title = text; });
export const Note = pattern((s: PatternState<State>) => {
  const about = generateText({ prompt: s.note });
  const named = generateText({ prompt: s.title });
  return {
    write: write(s),
    name: name(s),
    note: about.error !== undefined ? "refused" : about.result ?? "waiting",
    title: named.result ?? "waiting",
  };
});"#;

/// Sends a stored text in the path of a page's request and in the body of a
/// verb's.
const WEB: &str = r#"import { fetch, fetchText, handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { place: Default<string, "Lisbon"> }
const post = handler<{ text: string }, State>(({ text }) => {
  fetch({ sink: "board", method: "POST", url: "/", body: text });
});
export const Web = pattern((s: PatternState<State>) => {
  const found = fetchText({ url: `/weather/${s.place}` });
  return { post: post(s), weather: found.error !== undefined ? "refused" : found.result ?? "waiting" };
});"#;

fn did(person: u8) -> String {
    SigningKey::from_seed(&[person; 32]).did().to_string()
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Passes on the lines of `source` as they arrive.
fn lines(source: impl Read + Send + 'static) -> Receiver<String> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        for line in BufReader::new(source).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    receiver
}

/// A model and a website at one address, which report each request.
struct Provider {
    address: SocketAddr,
    requests: Receiver<String>,

    /// Whether a request gets no answer until its connection ends.
    silent: Arc<AtomicBool>,
}

impl Provider {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, requests) = channel();
        let silent = Arc::new(AtomicBool::new(false));
        let quiet = silent.clone();
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let (sender, quiet) = (sender.clone(), quiet.clone());
                thread::spawn(move || Self::answer(stream, &sender, &quiet));
            }
        });
        Self {
            address,
            requests,
            silent,
        }
    }

    fn answer(stream: TcpStream, requests: &Sender<String>, silent: &AtomicBool) {
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            if reader.read_line(&mut head).unwrap_or(0) == 0 {
                return;
            }
        }
        let length = head
            .lines()
            .filter_map(|line| line.split_once(": "))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, value)| value.parse().unwrap());
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        let _ = requests.send(format!("{}\n{body}", head.lines().next().unwrap()));
        if silent.load(Ordering::SeqCst) {
            let _ = reader.read(&mut [0]);
            return;
        }
        let (kind, reply) = if head.starts_with("POST /v1/chat/completions ") {
            let head = head.to_ascii_lowercase();
            for header in ["authorization: bearer token", "x-caller: answer"] {
                assert!(head.contains(header), "{head}");
            }
            let body: Value = serde_json::from_str(&body).unwrap();
            let asked = body["messages"].as_array().unwrap().last().unwrap();
            let text = format!("Answer to {}", asked["content"].as_str().unwrap());
            let message = json!({ "role": "assistant", "content": text });
            let reply = json!({ "choices": [{ "message": message }] }).to_string();
            ("application/json", reply)
        } else {
            ("text/plain", "Sunny".to_owned())
        };
        let _ = write!(
            reader.get_mut(),
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: \
             close\r\n\r\n{reply}",
            reply.len()
        );
    }

    /// Waits for the next request, which must hold `text`.
    fn receives(&self, text: &str) {
        let request = self.requests.recv_timeout(LIMIT).unwrap();
        assert!(request.contains(text), "{request}");
    }

    /// Requires that no request has arrived beside those received.
    fn received_nothing_else(&self) {
        assert_eq!(self.requests.try_iter().collect::<Vec<_>>(), [""; 0]);
    }
}

/// A deployment and the server that runs it.
struct Host {
    dir: TempDir,
    deployment: String,
    server: Option<(Process, String)>,
}

impl Host {
    fn start(provider: &Provider, services: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let init = Command::new(env!("CARGO_BIN_EXE_cf"))
            .arg("init")
            .arg(root)
            .args(["--creator-key", &did(1), "--any-creator-limit", "3"])
            .output()
            .unwrap();
        assert!(init.status.success(), "{init:?}");
        let init: Value = serde_json::from_slice(&init.stdout).unwrap();
        let origin = format!("http://{}", provider.address);
        let credential = json!({ "origin": origin, "bearer": "TOKEN" });
        fs::write(root.join("model.json"), credential.to_string()).unwrap();
        let config = root.join("server.json");
        let mut settings: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        settings["services"] = services;
        fs::write(config, settings.to_string()).unwrap();
        let mut host = Self {
            dir,
            deployment: init["deployment"].as_str().unwrap().to_owned(),
            server: None,
        };
        host.restart();
        host
    }

    /// Ends the server without notice, if one runs, and starts it.
    fn restart(&mut self) {
        self.server = None;
        let mut process = Process(
            Command::new(env!("CARGO_BIN_EXE_cf"))
                .arg("serve")
                .arg(self.dir.path())
                .env("CF_LISTEN", "127.0.0.1:0")
                .env_remove("CF_AUTHORITY")
                .env_remove("CF_SIGNING_SEED_FILE")
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let log = lines(process.0.stderr.take().unwrap());
        let address = loop {
            let line = log.recv_timeout(LIMIT).unwrap();
            if let Some(address) = line.strip_prefix("Compiled-row server listening on ") {
                break address.trim().to_owned();
            }
        };
        thread::spawn(move || log.iter().for_each(|line| eprintln!("{line}")));
        self.server = Some((process, format!("ws://{address}")));
    }

    fn command(&self, person: u8, args: &[&str]) -> Command {
        let cli = env!("CARGO_BIN_EXE_cf");
        let mut command = if args.contains(&"--confirm-stdin") {
            let mut terminal = Command::new("python3");
            let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/terminal_input.py");
            terminal.arg(script).arg(cli);
            terminal
        } else {
            Command::new(cli)
        };
        command
            .current_dir(self.dir.path())
            .env_remove("CF_KEY_FILE")
            .env("CF_SEED", hex::encode([person; 32]))
            .env("CF_SERVER", &self.server.as_ref().unwrap().1)
            .env("CF_DEPLOYMENT", &self.deployment)
            .env("CF_JOURNAL", self.dir.path().join("journal"))
            .args(args);
        command
    }

    /// Runs a command to its end and returns its reply.
    fn cf(&self, person: u8, args: &[&str]) -> Value {
        let mut child = self
            .command(person, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(b"yes\n");
        let output = child.wait_with_output().unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{args:?} {output:?}"))
    }

    fn done(&self, person: u8, args: &[&str]) -> Value {
        let reply = self.cf(person, args);
        assert_eq!(reply["status"], "committed", "{args:?} {reply}");
        reply
    }

    /// Lets `subject` read the space.
    fn admits(&self, person: u8, space: &str, subject: &str) {
        self.done(
            person,
            &["grant", space, subject, "reader", "--confirm-stdin"],
        );
    }

    fn save(&self, person: u8, space: &str, source: &Path) -> Value {
        let lock = format!("{person}.lock");
        self.done(
            person,
            &["save", space, source.to_str().unwrap(), "--lock", &lock],
        )
    }

    fn file(&self, source: &str) -> PathBuf {
        let path = self.dir.path().join("main.tsx");
        fs::write(&path, source).unwrap();
        path
    }

    /// Makes a space that only `person` may read, with an instance of `source`.
    fn install(&self, person: u8, source: &Path) -> (String, String) {
        let space = self.cf(person, &["create"]);
        let space = space["address"].as_str().unwrap();
        let saved = self.save(person, space, source);
        let lineage = saved["lineage"].as_str().unwrap();
        let made = self.done(person, &["instantiate", space, lineage]);
        (space.into(), made["instance"].as_str().unwrap().into())
    }

    /// Opens a view and keeps it open.
    fn page(&self, person: u8, view: &str) -> Page {
        let mut process = Process(
            self.command(person, &["session"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut input = process.0.stdin.take().unwrap();
        writeln!(
            input,
            "{}",
            json!({ "id": 1, "op": "follow", "address": view })
        )
        .unwrap();
        Page {
            replies: lines(process.0.stdout.take().unwrap()),
            _session: (process, input),
        }
    }
}

struct Page {
    replies: Receiver<String>,
    _session: (Process, std::process::ChildStdin),
}

impl Page {
    /// Waits until the view changes to hold `text`.
    fn shows(&self, text: &str) {
        let mut seen = vec![];
        loop {
            match self.replies.recv_timeout(LIMIT) {
                Ok(reply) if reply.contains(text) => return,
                Ok(reply) => seen.push(reply),
                Err(error) => panic!("{text:?} did not appear ({error}): {seen:#?}"),
            }
        }
    }
}

fn model(provider: &Provider) -> Value {
    json!({
        "kind": "model",
        "address": format!("http://{}/v1/chat/completions", provider.address),
        "credential_file": "model.json",
        // An answer may repeat this value, unlike the token.
        "headers": { "x-caller": "Answer" },
        "models": ["small"],
    })
}

#[test]
fn people_ask_a_model_in_their_own_spaces() {
    let provider = Provider::start();
    let mut host = Host::start(&provider, json!({ "model": model(&provider) }));
    let ask = |host: &Host, person, instance: &str, question: &str| {
        let argument = json!({ "detail": { "message": question } }).to_string();
        host.done(person, &["call", &format!("{instance}/ask"), &argument]);
        provider.receives(question);
    };
    let mut spaces = vec![];
    for person in [1, 2] {
        let (space, instance) = host.install(person, Path::new(LLM));
        let page = host.page(person, &format!("{instance}/response"));
        ask(&host, person, &instance, "Why is the sky blue?");
        page.shows("Answer to Why is the sky blue?");
        spaces.push((space, instance));
    }
    let (space, instance) = spaces.remove(0);
    let response = format!("{instance}/response");

    // Somebody who may read the space reads the same answer.
    host.admits(1, &space, &did(3));
    host.page(3, &response)
        .shows("Answer to Why is the sky blue?");

    // The server ends while the model works.
    provider.silent.store(true, Ordering::SeqCst);
    let page = host.page(1, &response);
    ask(&host, 1, &instance, "And at night?");
    drop(page);
    host.server = None;
    provider.silent.store(false, Ordering::SeqCst);
    host.restart();
    host.page(1, &response).shows("Answer to And at night?");
    provider.receives("And at night?");

    // A new version of the pattern uses the same service.
    let source = fs::read_to_string(LLM).unwrap();
    let changed = source.replace("Your Question:", "You asked:");
    assert_ne!(source, changed);
    host.save(1, &space, &host.file(&changed));
    let page = host.page(1, &response);
    ask(&host, 1, &instance, "And on Mars?");
    page.shows("Answer to And on Mars?");
    provider.received_nothing_else();
}

#[test]
fn a_model_receives_no_text_that_only_its_writer_may_read() {
    let provider = Provider::start();
    let host = Host::start(&provider, json!({ "model": model(&provider) }));
    let (_, instance) = host.install(1, &host.file(NOTE));
    let [note, title] = ["note", "title"].map(|view| host.page(1, &format!("{instance}/{view}")));
    let call = |verb: &str, text: &str| {
        let argument = json!({ "text": text }).to_string();
        host.done(1, &["call", &format!("{instance}/{verb}"), &argument]);
    };
    call("write", "My secret");
    note.shows("refused");
    call("name", "Plans");
    title.shows("Answer to Plans");
    let requests = provider.requests.try_iter().collect::<Vec<_>>();
    assert!(!requests.concat().contains("secret"), "{requests:?}");
}

#[test]
fn a_service_that_everyone_can_read_takes_requests_only_from_public_spaces() {
    let provider = Provider::start();
    let origin = format!("http://{}/", provider.address);
    let host = Host::start(
        &provider,
        json!({
            "http": { "kind": "http", "address": origin, "recipient": "everyone" },
            "board": {
                "kind": "post", "address": format!("{origin}board"), "recipient": "everyone",
            },
        }),
    );
    let (space, instance) = host.install(1, &host.file(WEB));
    let weather = format!("{instance}/weather");
    let post = ["call", &format!("{instance}/post"), r#"{"text":"Hello"}"#];
    host.page(1, &weather).shows("refused");
    assert_ne!(host.cf(1, &post)["status"], "committed");
    provider.received_nothing_else();

    host.admits(1, &space, "everyone");
    host.page(1, &weather).shows("Sunny");
    provider.receives("GET /weather/Lisbon ");
    host.done(1, &post);
    provider.receives("POST /board HTTP/1.1\nHello");
    provider.received_nothing_else();
}
