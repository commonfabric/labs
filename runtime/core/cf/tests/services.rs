//! Runs `cf serve` as an operator does, with the files that `cf init` writes and
//! an entry for each service. No test opens a store or gives a person, a space or
//! a pattern a permission for a service.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    cell::RefCell,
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

/// Shows how the request for the last question ended.
const ANSWER: &str = r#"import { generateText, handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { question: Default<string, ""> }
const ask = handler<{ detail: { message: string } }, State>(({ detail }, s) => { s.question = detail.message; });
export const Answer = pattern((s: PatternState<State>) => {
  const answer = generateText({ prompt: `Q: ${s.question}` });
  return {
    ask: ask(s),
    answer: answer.error !== undefined ? `failed: ${answer.error}` : answer.result ?? "waiting",
  };
});"#;

/// Asks an agent about each new text.
const AGENT: &str = r#"import { agent, handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { text: Default<string, ""> }
const write = handler<{ text: string }, State>(({ text }, s) => { s.text = text; });
export const Summary = pattern((s: PatternState<State>) => {
  const answer = agent<{ summary: string }>(s.text === "" ? undefined : { prompt: ["Summarize", s.text] });
  return { write: write(s), text: s.text, summary: answer.error ?? "waiting" };
});"#;

/// Asks a model and a web service about a note that only its writer may read, and
/// the model about a title.
const NOTE: &str = r#"import { fetchText, generateText, handler, pattern, type Confidential, type CurrentPrincipal, type Default, type PatternState } from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface State { note: Private<Default<string, "">>; title: Default<string, ""> }
const write = handler<{ text: string }, State>(({ text }, s) => { s.note = text; });
const name = handler<{ text: string }, State>(({ text }, s) => { s.title = text; });
export const Note = pattern((s: PatternState<State>) => {
  const about = generateText({ prompt: s.note });
  const found = fetchText({ url: `/notes/${s.note}` });
  const named = generateText({ prompt: s.title });
  return {
    write: write(s),
    name: name(s),
    note: about.error !== undefined ? `refused: ${about.error}` : about.result ?? "waiting",
    found: found.error !== undefined ? `refused: ${found.error}` : found.result ?? "waiting",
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
  return { post: post(s), weather: found.error !== undefined ? `refused: ${found.error}` : found.result ?? "waiting" };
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

    /// While this is set, a request gets no answer.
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
        while silent.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10));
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
        } else if head.starts_with("POST /v1/embeddings ") {
            let body: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(body["model"], "tiny");
            assert_eq!(body["dimensions"], 2);
            let embedding = match body["input"].as_str().unwrap() {
                "feline" | "kitten" => [1, 0],
                "train" => [0, 1],
                other => panic!("unexpected input {other}"),
            };
            (
                "application/json",
                json!({"data": [{"embedding": embedding}]}).to_string(),
            )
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
    log: Receiver<String>,

    /// The lines of the log so far.
    logged: RefCell<Vec<String>>,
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
        let mut host = Self {
            dir,
            deployment: init["deployment"].as_str().unwrap().to_owned(),
            server: None,
            log: channel().1,
            logged: Default::default(),
        };
        host.configure(services);
        host.restart();
        host
    }

    /// Sets the services that the server offers from its next start.
    fn configure(&self, services: Value) {
        let config = self.dir.path().join("server.json");
        let mut settings: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        settings["services"] = services;
        fs::write(config, settings.to_string()).unwrap();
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
        // A space with unfinished requests opens before the server listens.
        let mut logged = vec![];
        let address = loop {
            let line = log.recv_timeout(LIMIT).unwrap();
            if let Some(address) = line.strip_prefix("Compiled-row server listening on ") {
                break address.trim().to_owned();
            }
            logged.push(line);
        };
        self.logged.replace(logged);
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in log.iter() {
                eprintln!("{line}");
                let _ = sender.send(line);
            }
        });
        self.log = lines;
        self.server = Some((process, format!("ws://{address}")));
    }

    /// Waits until a line of the server's log holds `text`.
    fn logs(&self, text: &str) {
        let mut logged = self.logged.borrow_mut();
        while !logged.iter().any(|line| line.contains(text)) {
            logged.push(self.log.recv_timeout(LIMIT).expect(text));
        }
    }

    /// Puts the present port into an address. Each start listens on another one.
    fn here(&self, text: &str) -> String {
        let Some((_, path)) = text
            .strip_prefix("cf://")
            .and_then(|rest| rest.split_once('/'))
        else {
            return text.into();
        };
        let server = &self.server.as_ref().unwrap().1;
        format!("cf://{}/{path}", server.strip_prefix("ws://").unwrap())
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
            .args(args.iter().map(|arg| self.here(arg)));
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

    /// Gives `subject` a role in the space.
    fn admits(&self, person: u8, space: &str, subject: &str, role: &str) {
        self.done(person, &["grant", space, subject, role, "--confirm-stdin"]);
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
        (space.into(), self.instantiate(person, space, source))
    }

    fn instantiate(&self, person: u8, space: &str, source: &Path) -> String {
        let saved = self.save(person, space, source);
        let lineage = saved["lineage"].as_str().unwrap();
        let made = self.done(person, &["instantiate", space, lineage]);
        made["instance"].as_str().unwrap().into()
    }

    /// Asks a question in an instance of `LLM`.
    fn ask(&self, person: u8, instance: &str, question: &str) {
        let argument = json!({ "detail": { "message": question } }).to_string();
        self.done(person, &["call", &format!("{instance}/ask"), &argument]);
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
            json!({ "id": 1, "op": "follow", "address": self.here(view) })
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

const SEARCH: &str = r#"import { embed, handler, nearest, pattern, type Confidential, type CurrentPrincipal, type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
interface Item { title: string }
interface State { items: Default<Item[], []> }
const add = handler<{ title: string }, State>(({ title }, s) => { s.items.push({title}); });
export const Search = pattern((s: PatternState<State>) => {
  const query = embed({sink: "encoder", text: "feline"});
  const hits = query.result === undefined ? [] :
    nearest(s.items, row => embed({sink: "encoder", text: row.title}).result, query.result).slice(0, 1);
  return {add: add(s), hit: hits.map(hit => hit.row.title).join(",")};
});"#;

fn search(provider: &Provider, source: &str) -> (Host, String, String) {
    let host = Host::start(
        provider,
        json!({"encoder": {
            "kind": "embed", "model": "tiny", "dimension": 2,
            "address": format!("http://{}/v1/embeddings", provider.address),
            "credential_file": "model.json"
        }}),
    );
    let (space, instance) = host.install(1, &host.file(source));
    for title in ["train", "kitten"] {
        let argument = json!({"title": title}).to_string();
        host.done(1, &["call", &format!("{instance}/add"), &argument]);
        // A stored row needs its embedding before any page opens.
        provider.receives(title);
    }
    (host, space, format!("{instance}/hit"))
}

#[test]
fn semantic_search_ranks_by_meaning_and_reuses_stored_answers() {
    let provider = Provider::start();
    let (mut host, _, hit) = search(&provider, SEARCH);
    host.page(1, &hit).shows("kitten");
    provider.receives("feline");
    host.restart();
    host.page(1, &hit).shows("kitten");
    provider.received_nothing_else();
}

#[test]
fn semantic_search_does_not_show_another_readers_private_hit() {
    // A strict search over a shared list must refuse the whole read when
    // any row is withheld (LABEL-39 and LABEL-85).
    let reply = private_search("Confidential<Default<Item[], []>, Own>");
    assert_eq!(reply, json!({"status":"refused", "class":"not-found"}));
}

#[test]
fn semantic_search_indexes_the_writers_personal_list_before_any_page_opens() {
    // The second reader has a separate, empty list.
    let reply = private_search("PerUser<Default<Item[], []>>");
    assert_hit(&reply, "");
}

/// Reads as a second member, then checks that the writer still sees the hit.
fn private_search(items: &str) -> Value {
    let provider = Provider::start();
    let source = SEARCH.replace("Default<Item[], []>", items);
    let (host, space, hit) = search(&provider, &source);
    host.page(1, &hit).shows("kitten");
    host.admits(1, &space, &did(2), "reader");
    let reply = host.cf(2, &["read", &hit]);
    assert_hit(&host.cf(1, &["read", &hit]), "kitten");
    reply
}

/// The export is a single string, including when the search has no hits.
fn assert_hit(reply: &Value, expected: &str) {
    let fields: Vec<_> = reply["edits"]
        .as_array()
        .unwrap_or_else(|| panic!("Expected search results, got {reply}"))
        .iter()
        .filter_map(|edit| edit["fields"].as_object())
        .flat_map(|fields| fields.values())
        .collect();
    assert_eq!(fields, [&json!(expected)], "{reply}");
}

#[test]
fn semantic_search_in_a_rule_does_not_wait_for_a_page() {
    let provider = Provider::start();
    let host = Host::start(
        &provider,
        json!({"encoder": {
            "kind": "embed", "model": "tiny", "dimension": 2,
            "address": format!("http://{}/v1/embeddings", provider.address)
        }}),
    );
    let source = r#"import { embed, handler, once, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { term: Default<string, "">; status: Default<string, "waiting"> }
const ask = handler<{text: string}, State>(({text}, s) => { s.term = text; });
const save = handler<{text: string}, State>(({text}, s) => { s.status = text; });
export const Result = pattern((s: PatternState<State>) => {
  const write = save(s);
  const query = s.term === "" ? undefined : embed({sink: "encoder", text: s.term});
  const done = once(write, query === undefined || query.result === undefined ? undefined : {text: "encoded"});
  return {write, ask: ask(s), pending: done.pending, status: s.status};
});"#;
    let (_, instance) = host.install(1, &host.file(source));
    host.done(
        1,
        &["call", &format!("{instance}/ask"), r#"{"text":"feline"}"#],
    );
    provider.receives("feline");
    host.page(1, &format!("{instance}/status")).shows("encoded");
    provider.received_nothing_else();
}

#[test]
fn people_ask_a_model_in_their_own_spaces() {
    let provider = Provider::start();
    let mut host = Host::start(&provider, json!({ "model": model(&provider) }));
    let ask = |host: &Host, person, instance: &str, question: &str| {
        host.ask(person, instance, question);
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
    host.admits(1, &space, &did(3), "reader");
    host.page(3, &response)
        .shows("Answer to Why is the sky blue?");

    // A new version of the pattern uses the same service.
    let source = fs::read_to_string(LLM).unwrap();
    let changed = source.replace("Your Question:", "You asked:");
    assert_ne!(source, changed);
    host.save(1, &space, &host.file(&changed));
    let page = host.page(1, &response);
    ask(&host, 1, &instance, "And on Mars?");
    page.shows("Answer to And on Mars?");

    // The server ends while the model works.
    provider.silent.store(true, Ordering::SeqCst);
    ask(&host, 1, &instance, "And at night?");
    drop(page);
    host.server = None;
    provider.silent.store(false, Ordering::SeqCst);
    host.restart();
    host.page(1, &response).shows("Answer to And at night?");
    provider.receives("And at night?");
    provider.received_nothing_else();
}

#[test]
fn a_service_receives_a_private_text_only_if_nobody_else_can_read_it_there() {
    let provider = Provider::start();
    let services = |recipient: &str| {
        let mut model = model(&provider);
        model["recipient"] = recipient.into();
        let address = format!("http://{}/", provider.address);
        let http = json!({ "kind": "http", "address": address, "recipient": recipient });
        json!({ "model": model, "http": http })
    };
    let mut host = Host::start(&provider, services("deployment"));
    let (space, instance) = host.install(1, &host.file(NOTE));
    let call = |host: &Host, verb: &str, text: &str| {
        let argument = json!({ "text": text }).to_string();
        host.done(1, &["call", &format!("{instance}/{verb}"), &argument]);
    };
    let views = ["note", "found", "title"].map(|view| format!("{instance}/{view}"));

    call(&host, "write", "secret");
    host.page(1, &views[0]).shows("Answer to secret");
    host.page(1, &views[1]).shows("Sunny");
    let requests = provider.requests.try_iter().collect::<Vec<_>>();
    let sent = |start: &str| {
        requests
            .iter()
            .any(|r| r.starts_with(start) && r.contains("secret"))
    };
    assert!(sent("POST ") && sent("GET /notes/"), "{requests:?}");

    host.server = None;
    host.configure(services("everyone"));
    host.restart();
    host.admits(1, &space, "everyone", "reader");
    call(&host, "write", "hidden");
    call(&host, "name", "Plans");
    host.page(1, &views[0]).shows("refused: Denied");
    host.page(1, &views[1]).shows("refused: Denied");
    host.page(1, &views[2]).shows("Answer to Plans");
    let requests = provider.requests.try_iter().collect::<Vec<_>>();
    assert!(!requests.concat().contains("hidden"), "{requests:?}");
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
                "kind": "post", "address": format!("{origin}board?room=1"), "recipient": "everyone",
            },
        }),
    );
    let (space, instance) = host.install(1, &host.file(WEB));
    let weather = format!("{instance}/weather");
    let post = ["call", &format!("{instance}/post"), r#"{"text":"Hello"}"#];
    host.page(1, &weather).shows("refused: Unsupported");
    assert_ne!(host.cf(1, &post)["status"], "committed");
    host.logs("to the service \"board\": it takes requests only from a space that everybody");
    provider.received_nothing_else();

    host.admits(1, &space, "everyone", "reader");
    host.page(1, &weather).shows("Sunny");
    provider.receives("GET /weather/Lisbon ");
    host.done(1, &post);
    provider.receives("POST /board?room=1 HTTP/1.1\nHello");

    // The answer that the space has stays there when it is private again.
    host.done(1, &["revoke", &space, "everyone", "--confirm-stdin"]);
    host.page(1, &weather).shows("Sunny");
    provider.received_nothing_else();
}

/// Ben made the pattern, and leaves the space while the model works.
#[test]
fn a_page_shows_an_answer_after_its_maker_has_left_the_space() {
    let provider = Provider::start();
    let host = Host::start(&provider, json!({ "model": model(&provider) }));
    let space = host.cf(1, &["create"]);
    let space = space["address"].as_str().unwrap();
    host.admits(1, space, &did(2), "owner");
    let instance = host.instantiate(2, space, &host.file(ANSWER));
    let page = host.page(1, &format!("{instance}/answer"));
    provider.receives("Q: ");
    page.shows("Answer to Q: ");

    provider.silent.store(true, Ordering::SeqCst);
    host.ask(1, &instance, "Who are you?");
    provider.receives("Who are you?");
    host.done(1, &["revoke", space, &did(2), "--confirm-stdin"]);
    provider.silent.store(false, Ordering::SeqCst);
    page.shows("Answer to Q: Who are you?");

    host.ask(1, &instance, "And now?");
    provider.receives("And now?");
    page.shows("Answer to Q: And now?");
    provider.received_nothing_else();
}

/// The operator takes one of two services away while it works on an answer.
#[test]
fn a_request_waits_until_its_service_is_back() {
    let provider = Provider::start();
    let other = json!({
        "kind": "http",
        "address": format!("http://{}/", provider.address),
        "recipient": "deployment",
    });
    let both = json!({ "model": model(&provider), "http": other });
    let mut host = Host::start(&provider, both.clone());
    let (_, instance) = host.install(1, &host.file(ANSWER));
    let answer = format!("{instance}/answer");
    let page = host.page(1, &answer);
    page.shows("Answer to Q: ");
    provider.receives("Q: ");
    provider.silent.store(true, Ordering::SeqCst);
    host.ask(1, &instance, "Who are you?");
    provider.receives("Who are you?");
    drop(page);
    host.server = None;
    provider.silent.store(false, Ordering::SeqCst);

    host.configure(json!({ "http": other }));
    host.restart();
    host.page(1, &answer).shows("failed: MissingService");
    host.logs("wait for a service that this server no longer has");
    provider.received_nothing_else();

    host.configure(both);
    host.restart();
    host.page(1, &answer).shows("Answer to Q: Who are you?");
    provider.receives("Who are you?");
    provider.received_nothing_else();
}

#[test]
fn the_log_names_what_a_person_does_not_see() {
    let provider = Provider::start();
    let origin = format!("http://{}/", provider.address);
    let services = json!({
        "http": {
            "kind": "http", "address": origin, "recipient": "deployment", "methods": ["POST"],
        },
        "model": model(&provider),
    });
    let host = Host::start(&provider, services);
    let (_, instance) = host.install(1, &host.file(WEB));
    let post = ["call", &format!("{instance}/post"), r#"{"text":"Hello"}"#];
    assert_ne!(host.cf(1, &post)["status"], "committed");
    host.logs("Refused a request because the server has no such service");
    host.page(1, &format!("{instance}/weather"))
        .shows("refused: Destination");
    host.logs("to the service \"http\": a page can only read, with GET");

    let other = ANSWER.replace("prompt:", "model: \"huge\", prompt:");
    assert_ne!(ANSWER, other);
    let (_, instance) = host.install(2, &host.file(&other));
    host.page(2, &format!("{instance}/answer"))
        .shows("failed: Destination");
    host.logs("to the service \"model\": its \"models\" do not list the one");
    let logged = host.logged.borrow().concat();
    assert!(!logged.contains("board"), "{logged}");
    assert!(!logged.contains("huge"), "{logged}");
    provider.received_nothing_else();
}

/// The built-in harness queues a request even when no worker is connected.
#[test]
fn an_agent_request_waits_for_a_worker_until_the_requester_cancels() {
    let provider = Provider::start();
    let host = Host::start(&provider, json!({}));
    let (space, instance) = host.install(1, &host.file(AGENT));
    let summary = host.page(1, &format!("{instance}/summary"));
    summary.shows("waiting");
    host.done(
        1,
        &[
            "call",
            &format!("{instance}/write"),
            r#"{"text":"A long text"}"#,
        ],
    );
    host.page(1, &format!("{space}/~space/requests"))
        .shows("waiting");
    let list = host.cf(1, &["agent", "ls", "--queue", &space]);
    let requests = list["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 1, "{list}");
    let request = &requests[0];
    assert_eq!(request["status"], "pending");
    let id = request["id"].as_str().unwrap();
    let canceled = host.done(1, &["agent", "cancel", id, "--queue", &space]);
    assert_eq!(canceled["request"]["status"], "canceled");
    summary.shows("The agent request was canceled.");
    host.page(1, &format!("{instance}/text"))
        .shows("A long text");
    provider.received_nothing_else();
}
