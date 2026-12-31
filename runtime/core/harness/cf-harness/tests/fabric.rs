//! Drives the binary and the kit's gateway against a separate `cf serve`.
//! Build `cf` in the same profile and run this test with `--include-ignored`.

#![cfg(not(target_arch = "wasm32"))]

#[path = "support/command.rs"]
mod command;
#[path = "support/registry.rs"]
mod registry;
mod support;

use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use harness_kit::temp::TempDir;
use serde_json::{Value, json};

use support::*;

const BAKERY: &str = r#"import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
interface State {orders: Default<{bread:string}[], []>}
const order = handler<{bread: string}, State>(({bread}, state) => { state.orders.push({bread}); });
export const Bakery = pattern((state: PatternState<State>) => ({orders:state.orders, order:order(state)}));"#;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Bakery {
    _server: Server,
    dir: TempDir,
    origin: String,
    deployment: String,
    agent: String,
    home: String,
    app: String,
    lineage: String,
}

fn cf() -> PathBuf {
    Path::new(BINARY).with_file_name("cf")
}

fn run(command: &mut Command) -> Value {
    let o = command.output().unwrap();
    assert!(
        o.status.success(),
        "{command:?}: {} {}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

impl Bakery {
    fn start() -> Self {
        let dir = TempDir::new("bakery").unwrap();
        let path = dir.path();
        let cli = || {
            let mut c = Command::new(cf());
            c.env_clear().current_dir(path);
            c
        };
        let agent = run(cli().args(["keygen", "agent"]))["did"]
            .as_str()
            .unwrap()
            .to_owned();
        run(cli().args(["keygen", "owner"]));
        let init = run(cli().args([
            "init",
            "deployment",
            "--creator-key",
            "owner",
            "--listen",
            "127.0.0.1:0",
        ]));
        let mut server = Server(
            cli()
                .args(["serve", "deployment", "--compile-mode", "in-process"])
                .env("TOKIO_WORKER_THREADS", "2")
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut reader = BufReader::new(server.0.stderr.take().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let addr = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("{line}"));
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut reader, &mut std::io::stderr());
        });
        let mut fixture = Self {
            _server: server,
            dir,
            origin: format!("ws://{addr}"),
            agent,
            deployment: init["deployment"].as_str().unwrap().into(),
            home: String::new(),
            app: String::new(),
            lineage: String::new(),
        };
        let home = fixture.owner(&["create", "--home"]);
        fixture.home = home["address"].as_str().unwrap().into();
        let expires = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis()
            + 600000;
        fixture.owner(&[
            "delegation",
            "issue",
            &fixture.home,
            &fixture.agent,
            "--acts-for",
            "--expires",
            &expires.to_string(),
            "--out",
            "link",
        ]);
        fs::write(fixture.dir.path().join("bakery.tsx"), BAKERY).unwrap();
        let saved = fixture.owner(&[
            "save",
            &fixture.home,
            "bakery.tsx",
            "--first",
            "--lock",
            "bakery.lock",
        ]);
        fixture.lineage = saved["lineage"].as_str().unwrap().into();
        fixture.app = fixture.owner(&["instantiate", &fixture.home, &fixture.lineage])["instance"]
            .as_str()
            .unwrap()
            .into();
        fixture
    }

    fn owner(&self, args: &[&str]) -> Value {
        run(Command::new(cf())
            .current_dir(self.dir.path())
            .env_clear()
            .env("CF_SERVER", &self.origin)
            .env("CF_DEPLOYMENT", &self.deployment)
            .env("CF_KEY_FILE", "owner")
            .env("CF_JOURNAL", "owner-journal")
            .args(args))
    }

    fn profile(&self, tools: &[&str]) -> Value {
        let p = self.dir.path();
        // The home is private to its owner, so a session there names them.
        json!({"ceiling":{"confidentiality":[[{"user":self.person()}]],"integrity":[]},"providers":[{"name":"bakery","trust":"mediator","mediator":"server","required":true,"tools":tools,
            "source":{"built_in":{"provider":"fabric","settings":{
                "target":self.app,"identity":p.join("agent"),"delegation":[p.join("link")],
                "deployment":self.deployment,"journal":p.join("agent-journal")}}}}]})
    }

    fn person(&self) -> &str {
        self.home.split('/').next_back().unwrap()
    }

    /// Moves the bakery to a space that everyone can read, which the owner
    /// confirms at a terminal. A home stays private to its owner.
    fn open_to_everyone(&mut self) {
        let created = self.owner(&["create"]);
        let space = created["address"].as_str().unwrap();
        let mut child = Command::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/terminal_input.py"
            ))
            .arg(cf())
            .args(["grant", space, "everyone", "reader", "--confirm-stdin"])
            .current_dir(self.dir.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("CF_SERVER", &self.origin)
            .env("CF_DEPLOYMENT", &self.deployment)
            .env("CF_KEY_FILE", "owner")
            .env("CF_JOURNAL", "owner-journal")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        std::io::Write::write_all(&mut input, b"yes\n").unwrap();
        drop(input);
        assert!(child.wait().unwrap().success());
        let saved = self.owner(&["save", space, "bakery.tsx", "--first"]);
        let lineage = saved["lineage"].as_str().unwrap();
        self.app = self.owner(&["instantiate", space, lineage])["instance"]
            .as_str()
            .unwrap()
            .into();
    }

    fn orders(&self) -> usize {
        self.orders_of(&self.app)
    }
    fn orders_of(&self, app: &str) -> usize {
        let read = self.owner(&["read", &format!("{app}/orders")]);
        read["edits"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["fields"].as_object())
            .flat_map(|f| f.values())
            .find_map(|v| v.as_array().map(Vec::len))
            .unwrap()
    }
}

fn order() -> Value {
    calls("order", json!({"bread":"rye"}))
}

fn states(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| {
            e.pointer("/body/record/outcome/disposition/state")?
                .as_str()
        })
        .collect()
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_4_5_6_16_and_t_run_13_delegated_bakery_then_revocation() {
    let b = Bakery::start();
    let invalid = calls(
        "fabric_save",
        json!({"entry":"bad.tsx","modules":{"bad.tsx":"export const broken = ;"}}),
    );
    let world = World::new(
        vec![
            order(),
            calls("orders", json!({})),
            invalid,
            says("Ordered."),
            held(order()),
        ],
        b.profile(&["order", "orders", "fabric_save"]),
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client
        .order(
            &session,
            "Order rye, check the orders and save the test pattern.",
        )
        .unwrap();
    let events = client.after_runs(&session, 1);
    assert_eq!(states(&events), ["ok", "ok", "refused"], "{events:#?}");
    assert_eq!(b.orders(), 1);
    let requests = world.gateway.recorded();
    let last = String::from_utf8_lossy(&requests[3].body);
    assert!(
        last.contains("bad.tsx") && last.contains("not-found"),
        "{last}"
    );
    assert!(
        !last.contains("cfrow1:") && !last.contains("cf://"),
        "{last}"
    );
    client.order(&session, "Order more rye.").unwrap();
    assert!(world.gateway.wait_for_step(4, LIMIT));
    b.owner(&["delegation", "revoke", &b.home, &b.agent]);
    world.gateway.release(4);
    let events = client.after_runs(&session, 2);
    let end = events.last().unwrap();
    let failure = &end["body"]["report"]["outcome"]["failure"];
    assert_eq!(failure["class"], "authority", "{end}");
    assert_eq!(failure["boundary"], "mediator");
    assert!(failure.get("detail").is_none());
    assert_eq!(b.orders(), 1);
    assert_eq!(world.gateway.recorded().len(), 5);
    let refused = client.open(None).unwrap_err();
    assert_eq!(refused.class.as_str(), "authority");
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_agent_6_10_and_t_tool_16_a_child_starts_with_its_own_write_floor() {
    let mut b = Bakery::start();
    // Where everyone can read, what the parent's session writes has a floor
    // that the shared list refuses, and what the public child writes has none.
    b.open_to_everyone();
    let mut parent = b.profile(&["order"]);
    parent["child_profiles"] = json!(["helper"]);
    parent["loop_tools"] = json!(["delegate"]);
    let world = World::new(
        vec![
            calls("delegate", json!({"profile":"helper","goal":"Order rye."})),
            order(),
            says("Placed."),
            order(),
            says("Done."),
        ],
        parent,
    );
    let mut child = world.profile.clone();
    child.child_profiles.clear();
    child.loop_tools.clear();
    child.ceiling = Default::default();
    world.write_named(&[("main", &world.profile), ("helper", &child)]);
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Order and delegate.").unwrap();
    let events = c.after_runs(&id, 1);
    assert_eq!(states(&events), ["ok", "refused"], "{events:#?}");
    assert_eq!(b.orders(), 1);
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_run_9_a_new_plan_keeps_the_name_and_replaces_its_schema() {
    let b = Bakery::start();
    b.owner(&["name", &b.home, "shop", &b.app]);
    let mut profile = b.profile(&["order"]);
    profile["providers"][0]["source"]["built_in"]["settings"]["target"] =
        json!(format!("{}/shop", b.home));
    let world = World::new(
        vec![
            held(order()),
            calls("order", json!({"loaf":"rye"})),
            says("Done."),
        ],
        profile,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Order rye.").unwrap();
    assert!(world.gateway.wait_for_step(0, LIMIT));
    let new = BAKERY
        .replace("{bread: string}", "{loaf: string}")
        .replace("({bread},", "({loaf},")
        .replace("push({bread})", "push({bread:loaf})");
    fs::write(b.dir.path().join("shop.tsx"), new).unwrap();
    let saved = b.owner(&["save", &b.home, "shop.tsx", "--first"]);
    let other = b.owner(&["instantiate", &b.home, saved["lineage"].as_str().unwrap()]);
    b.owner(&["unname", &b.home, "shop"]);
    b.owner(&["name", &b.home, "shop", other["instance"].as_str().unwrap()]);
    world.gateway.release(0);
    let events = c.after_runs(&id, 1);
    assert!(
        events.iter().any(|e| e["kind"] == "tool-described"
            && e["body"]["descriptor"]["input_schema"]["properties"]["loaf"]["type"] == "string"),
        "{events:#?}"
    );
    assert_eq!(states(&events), ["failed", "ok"]);
    assert_eq!(b.orders(), 0);
    assert_eq!(b.orders_of(other["instance"].as_str().unwrap()), 1);
}

const LONG_LIST: &str = r#"import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
interface Order {bread:string; place:number; done:boolean}
interface State {orders: Default<Order[], []>}
const placeOrders = handler<{breads: string[]}, State>(({breads}, state) => { for (const bread of breads) state.orders.push({bread, place:0, done:false}); });
const finishOrder = handler<{bread: string}, State>(({bread}, state) => { for (const o of state.orders.filter((o) => o.bread === bread)) o.done = true; });
const moveOrder = handler<{bread: string; place: number}, State>(({bread, place}, state) => { for (const o of state.orders.filter((o) => o.bread === bread)) o.place = place; });
export const Bakery = pattern((state: PatternState<State>) => ({
  orders: state.orders,
  openOrders: state.orders.filter((o) => !o.done).toSorted((a, b) => a.place - b.place),
  placeOrders: placeOrders(state), finishOrder: finishOrder(state), moveOrder: moveOrder(state)}));"#;

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_4_a_changing_list_is_read_in_pages_with_each_row_once() {
    let mut b = Bakery::start();
    fs::write(b.dir.path().join("long.tsx"), LONG_LIST).unwrap();
    let saved = b.owner(&["save", &b.home, "long.tsx", "--first"]);
    b.app = b.owner(&["instantiate", &b.home, saved["lineage"].as_str().unwrap()])["instance"]
        .as_str()
        .unwrap()
        .into();
    let bread = |i: usize| format!("bread {i}");
    let breads: Vec<_> = (0..500).map(bread).collect();
    b.owner(&[
        "call",
        &format!("{}/placeOrders", b.app),
        &json!({ "breads": breads }).to_string(),
    ]);

    // Each page after the first is read from the handle of the page before
    // it, which is the output of the call at `page`.
    let next = |page: usize| {
        let name = format!("page{page}");
        let mut step = calls(
            "openOrders",
            json!({"more":format!("{{{{capture.{name}}}}}")}),
        );
        step["capture"] = json!([{"name":name,"output_of":page,"pointer":"/more"}]);
        step
    };
    let steps = vec![
        calls("openOrders", json!({})),
        // The last row that was shown leaves the list.
        calls("finishOrder", json!({"bread":bread(99)})),
        next(0),
        // The last row that was shown moves behind every other row.
        calls("moveOrder", json!({"bread":bread(199),"place":1})),
        next(2),
        calls("placeOrders", json!({"breads":["bread 500"]})),
        // A row that was not shown moves ahead of every other row.
        calls("moveOrder", json!({"bread":bread(450),"place":-1})),
        next(4),
        next(7),
        next(8),
        // A page continues its own read and is nothing else.
        calls("orders", json!({"more":"{{capture.page0}}"})),
        calls("fabric_read", json!({"target":"{{capture.page0}}"})),
        says("Read."),
    ];
    let world = World::new(
        steps,
        b.profile(&[
            "orders",
            "openOrders",
            "placeOrders",
            "finishOrder",
            "moveOrder",
            "fabric_read",
        ]),
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Read every open order.").unwrap();
    let events = c.after_runs(&id, 1);
    let states = states(&events);
    let (read, misused) = states.split_at(10);
    assert_eq!(read, ["ok"; 10], "{events:#?}");
    assert_eq!(misused, ["failed"; 2], "{events:#?}");
    for event in events
        .iter()
        .filter(|e| e.pointer("/body/record/outcome/disposition/state") == Some(&json!("failed")))
    {
        let disposition = event.pointer("/body/record/outcome/disposition").unwrap();
        assert_eq!(disposition["class"], "invalid", "{event}");
        assert_eq!(disposition["correctable"], true, "{event}");
    }
    let reasons: Vec<_> = events
        .iter()
        .filter_map(|e| e.pointer("/body/record/outcome"))
        .filter(|outcome| outcome["disposition"]["state"] == "failed")
        .map(|outcome| outcome["view"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        reasons,
        [
            "The handle in `more` continues a read of another query or with other arguments.",
            "Expected a handle in a reference position"
        ]
    );
    let pages: Vec<_> = events
        .iter()
        .filter_map(|e| e.pointer("/body/record/outcome/view/fields"))
        .filter(|fields| fields["rows"].is_array())
        .collect();
    let read: Vec<Vec<_>> = pages
        .iter()
        .map(|page| {
            let rows = page["rows"].as_array().unwrap().iter();
            rows.map(|row| {
                let fields = row["fields"].as_object().unwrap();
                fields.values().find_map(Value::as_str).unwrap().to_owned()
            })
            .collect()
        })
        .collect();
    assert_eq!(
        read.iter().map(Vec::len).collect::<Vec<_>>(),
        [100, 100, 100, 100, 100, 1]
    );
    let expected: Vec<_> = (0..=500).map(bread).collect();
    let mut shown = read.concat();
    shown.sort_by_key(|bread| bread["bread ".len()..].parse::<usize>().unwrap());
    assert_eq!(shown, expected);
    let more: Vec<_> = pages.iter().map(|page| page["more"].is_string()).collect();
    assert_eq!(more, [true, true, true, true, true, false]);

    let path = world.export_directory("export");
    let files = c.export(&id, &path);
    let report: Value = serde_json::from_slice(&files["reports.jsonl"]).unwrap();
    let sources = report["sources"]["listed"].as_array().unwrap();
    let address = format!("{}/openOrders", b.app);
    assert!(sources.iter().all(|source| {
        source["kind"] == "query"
            && source["address"] == json!(address)
            && source["position"].is_u64()
            && source["label"].is_object()
            && source["whole"] == false
    }));
    let pages: Vec<_> = sources
        .iter()
        .map(|source| json!([source["before"], source["rows"], source["more"]]))
        .collect();
    assert_eq!(
        json!(pages),
        json!([
            [0, 100, true],
            [100, 100, true],
            [200, 100, true],
            [300, 100, true],
            [400, 100, true],
            [500, 1, false]
        ])
    );
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_4_a_read_by_handle_continues_with_its_next_page() {
    let b = Bakery::start();
    let orders: Vec<_> = (0..101)
        .map(|i| format!(r#"{{bread:"bread {i}";place:0;done:false}}"#))
        .collect();
    let source = LONG_LIST.replace(
        "Default<Order[], []>",
        &format!("Default<Order[], [{}]>", orders.join(",")),
    );
    fs::write(b.dir.path().join("long.tsx"), source).unwrap();
    let saved = b.owner(&["save", &b.home, "long.tsx", "--first"]);
    let owner = b.home.split('/').next_back().unwrap();
    let mut profile = b.profile(&["fabric_instantiate", "fabric_call", "fabric_read"]);
    profile["ceiling"] = json!({"confidentiality":[[{"user":owner}]],"integrity":[]});
    let shop = "{{capture.shop}}";
    let mut read = calls("fabric_read", json!({"target":shop,"query":"openOrders"}));
    read["capture"] = json!([{"name":"shop","output_of":0,"pointer":"/instance"}]);
    let mut next = calls(
        "fabric_read",
        json!({"target":shop,"query":"openOrders","more":"{{capture.page}}"}),
    );
    next["capture"] = json!([{"name":"page","output_of":1,"pointer":"/more"}]);
    let world = World::new(
        vec![
            calls(
                "fabric_instantiate",
                json!({"lineage":saved["lineage"],"bindings":{},"root":false}),
            ),
            read,
            next,
            // A verb is called only after its instance is described.
            calls(
                "fabric_call",
                json!({"instance":shop,"verb":"finishOrder","args":{"bread":"bread 0"}}),
            ),
            says("Read."),
        ],
        profile,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Open a shop and read its orders.").unwrap();
    let events = c.after_runs(&id, 1);
    assert_eq!(states(&events), ["ok", "ok", "ok", "failed"], "{events:#?}");
    let outcomes: Vec<_> = events
        .iter()
        .filter_map(|e| e.pointer("/body/record/outcome"))
        .collect();
    let rows = |outcome: &Value| outcome["view"]["fields"]["rows"].as_array().unwrap().len();
    assert_eq!(
        outcomes[1..3].iter().map(|o| rows(o)).collect::<Vec<_>>(),
        [100, 1]
    );
    assert_eq!(
        outcomes[3]["view"]["text"],
        "Describe the instance before calling a verb"
    );
}

#[path = "fabric/peer.rs"]
mod peer;

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_20_instances_include_the_persons_and_mark_the_agents() {
    let b = Bakery::start();
    let owner = b.home.split('/').next_back().unwrap();
    // The session's write floor must fit the destination of the order.
    let source = r#"import {pattern, handler, type PatternState, type Confidential, type Default} from "@commonfabric/pattern-language";
type Orders = Confidential<Default<{bread:string}[], []>, readonly [{
    type:"https://commonfabric.org/cfc/atom/User"; subject:"OWNER"
}]>;
interface State {title:string; orders:Orders}
const order = handler<{bread: string}, State>(({bread}, state) => { state.orders.push({bread}); });
export const NamedBakery = pattern((state: PatternState<State>) => ({heading:state.title, order:order(state)}));"#
        .replace("OWNER", owner);
    fs::write(b.dir.path().join("named.tsx"), source).unwrap();
    let saved = b.owner(&["save", &b.home, "named.tsx", "--first"]);
    let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
    let title = lock["exports"]["active"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(name, _)| name.starts_with("input:") && name.ends_with(".title"))
        .unwrap()
        .1
        .as_u64()
        .unwrap();
    let mut profile = b.profile(&[
        "fabric_instantiate",
        "fabric_instances",
        "fabric_name",
        "fabric_bind",
        "fabric_describe",
        "fabric_call",
        "fabric_read",
        "fabric_remove",
    ]);
    profile["ceiling"] = json!({"confidentiality":[[{"user":owner}]],"integrity":[]});
    let handle = "{{capture.shop}}";
    let mut describe = calls("fabric_describe", json!({"instance":handle}));
    describe["capture"] = json!([{"name":"shop","output_of":0,"pointer":"/instance"}]);
    let world = World::new(
        vec![
            calls(
                "fabric_instantiate",
                json!({"lineage":saved["lineage"],"bindings":{(title.to_string()):"Original"},"root":false}),
            ),
            describe,
            calls("fabric_instances", json!({})),
            calls("fabric_name", json!({"entity":handle,"name":"bakery"})),
            calls(
                "fabric_bind",
                json!({"instance":handle,"input":title,"binding":"Sourdough shop"}),
            ),
            calls("fabric_read", json!({"target":handle,"query":"heading"})),
            calls(
                "fabric_call",
                json!({"instance":handle,"verb":"order","args":{"bread":"rye"}}),
            ),
            calls("fabric_remove", json!({"instance":handle})),
            says("Done."),
        ],
        profile,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Create and inspect a bakery, then remove it.")
        .unwrap();
    let events = c.after_runs(&id, 1);
    assert_eq!(
        states(&events),
        ["ok", "ok", "ok", "ok", "ok", "ok", "ok", "ok"],
        "{events:#?}"
    );
    let requests = world.gateway.recorded();
    let listed = String::from_utf8_lossy(&requests[3].body);
    assert!(listed.matches("created_at").count() >= 2, "{listed}");
    let rows = events
        .iter()
        .find_map(|e| e.pointer("/body/record/outcome/view/fields/rows"))
        .unwrap()
        .as_array()
        .unwrap();
    for made in [true, false] {
        assert!(
            rows.iter().any(|r| r["fields"]["made_by_agent"] == made),
            "{rows:?}"
        );
    }
    assert!(!listed.contains("cfrow1:"));
    assert!(String::from_utf8_lossy(&requests[6].body).contains("Sourdough shop"));
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_20_ana_finds_and_renames_her_list_only_in_a_delegated_space() {
    let b = Bakery::start();
    fs::write(
        b.dir.path().join("list.tsx"),
        r#"import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
interface State {items: Default<{title:string}[], []>}
export const List = pattern((state: PatternState<State>) => ({items:state.items}));"#,
    )
    .unwrap();
    let list = || {
        let created = b.owner(&["create"]);
        let space = created["address"].as_str().unwrap();
        let saved = b.owner(&["save", space, "list.tsx", "--first"]);
        b.owner(&["instantiate", space, saved["lineage"].as_str().unwrap()]);
        space.to_owned()
    };
    let family = list();
    // Leave another space with an instance outside the grant.
    let _outside = list();
    let id = |address: &str| address.rsplit('/').next().unwrap().to_owned();
    b.owner(&[
        "delegation",
        "issue",
        &b.home,
        &b.agent,
        "--acts-for",
        "--grant-scope",
        &json!({"spaces":[b.person(), id(&family)]}).to_string(),
        "--out",
        "family",
    ]);
    let mut profile = b.profile(&["fabric_instances", "fabric_name"]);
    profile["providers"][0]["source"]["built_in"]["settings"]["delegation"] =
        json!([b.dir.path().join("family")]);
    let mut next = calls("fabric_instances", json!({"more":"{{capture.next}}"}));
    next["capture"] = json!([{"name":"next","output_of":0,"pointer":"/more"}]);
    let mut rename = calls(
        "fabric_name",
        json!({"entity":"{{capture.list}}","name":"shopping"}),
    );
    rename["capture"] = json!([{"name":"list","output_of":1,"pointer":"/rows/0/instance"}]);
    let world = World::new(
        vec![
            calls("fabric_instances", json!({})),
            next,
            rename,
            says("Done."),
        ],
        profile,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let session = c.open(None).unwrap().session;
    c.order(&session, "Find my list in Family and call it shopping.")
        .unwrap();
    let events = c.after_runs(&session, 1);
    assert_eq!(states(&events), ["ok", "ok", "ok"], "{events:#?}");
    let pages: Vec<_> = events
        .iter()
        .filter_map(|e| e.pointer("/body/record/outcome/view/fields"))
        .collect();
    assert_eq!(pages[0]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(pages[0]["rows"][0]["fields"]["lineage"], b.lineage);
    assert_eq!(pages[1]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(pages[1]["rows"][0]["fields"]["made_by_agent"], false);
    assert!(pages[1].get("more").is_none());
    assert!(
        b.owner(&["names", &family])
            .to_string()
            .contains("shopping")
    );
    assert!(
        !b.owner(&["names", &b.home])
            .to_string()
            .contains("shopping")
    );
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_12_two_conversations_acting_for_one_person_share_a_skill() {
    let b = Bakery::start();
    let registry = registry::Registry::start();
    // Authenticate the delegation without showing a private tool
    // description before the request to a public endpoint.
    let mut profile = b.profile(&[]);
    let source = registry.entry();
    profile["providers"]
        .as_array_mut()
        .unwrap()
        .extend([source, registry::reader()]);
    let world = World::new(
        vec![
            calls("acquire_skill", json!({"id":registry::ID})),
            says("Acquired."),
            calls(
                "read_skill_resource",
                json!({"skill":registry::ID,"path":"SKILL.md"}),
            ),
            says("Read."),
        ],
        profile,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let first = c.open(None).unwrap().session;
    c.order(&first, "Acquire the bread skill.").unwrap();
    let events = c.after_runs(&first, 1);
    assert_eq!(states(&events), ["ok"], "{events:#?}");
    let requests = registry.asked();

    let second = c.open(None).unwrap().session;
    assert_ne!(first, second);
    c.order(&second, "Read the bread skill.").unwrap();
    let events = c.after_runs(&second, 1);
    assert_eq!(states(&events), ["ok"], "{events:#?}");
    let outcome = events
        .iter()
        .find_map(|e| e.pointer("/body/record/outcome"))
        .unwrap();
    assert!(
        outcome["view"]["text"]
            .to_string()
            .contains("order_supplies")
    );
    assert_eq!(registry.asked(), requests);
}

#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_12_a_grandchild_reads_the_persons_skill_without_its_own_fabric_provider() {
    use harness_records::LoopTool;
    let b = Bakery::start();
    let registry = registry::Registry::start();
    let mut profile = b.profile(&[]);
    profile["providers"]
        .as_array_mut()
        .unwrap()
        .extend([registry.entry(), registry::reader()]);
    let world = World::new(
        vec![
            calls("acquire_skill", json!({"id":registry::ID})),
            calls(
                "delegate",
                json!({"profile":"helper","goal":"Have the reader check the bread skill."}),
            ),
            calls(
                "delegate",
                json!({"profile":"reader","goal":"Read the bread skill."}),
            ),
            calls(
                "read_skill_resource",
                json!({"skill":registry::ID,"path":"SKILL.md"}),
            ),
            says("Read."),
            says("Checked."),
            says("Done."),
        ],
        profile,
    );
    let mut parent = world.profile.clone();
    parent.child_profiles.push("helper".into());
    parent.loop_tools.push(LoopTool::Delegate);
    let mut reader = world.profile.clone();
    reader.providers.drain(..2);
    let mut helper = reader.clone();
    helper.child_profiles.push("reader".into());
    helper.loop_tools.push(LoopTool::Delegate);
    world.write_named(&[("main", &parent), ("helper", &helper), ("reader", &reader)]);
    let mut serving = world.serve();
    let c = &mut serving.client;
    let session = c.open(None).unwrap().session;
    c.order(
        &session,
        "Acquire the bread skill and have the helper check it.",
    )
    .unwrap();
    let events = c.after_runs(&session, 1);
    assert_eq!(states(&events), ["ok", "ok"], "{events:#?}");
    let requests = world.gateway.recorded();
    assert!(String::from_utf8_lossy(&requests[4].body).contains("order_supplies"));
}

// AGENT-36, T-TOOL-20. The server turns text at an instance input into an
// edge, so the tools take an instance as a handle and refuse its address.
#[test]
#[ignore = "requires a separately built cf executable"]
fn t_tool_20_a_handle_binds_an_instance_and_address_text_does_not() {
    let mut b = Bakery::start();
    let make = |entry: &str, body: &str, binding: Option<&str>| {
        let file = format!("{entry}.tsx");
        let source = format!(
            r#"import {{pattern, type InstanceRef, type PatternState}} from "@commonfabric/pattern-language";
export const {entry} = pattern({body});"#
        );
        fs::write(b.dir.path().join(&file), source).unwrap();
        let saved = b.owner(&["save", &b.home, &file, "--first"]);
        let lock: Value = serde_json::from_str(saved["lock"].as_str().unwrap()).unwrap();
        let input = lock["exports"]["active"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(name, _)| name.starts_with("input:"))
            .unwrap()
            .1
            .to_string();
        let lineage = saved["lineage"].as_str().unwrap().to_owned();
        let instance = binding.map(|value| {
            let bindings = json!({(input.clone()):value}).to_string();
            let made = b.owner(&["instantiate", &b.home, &lineage, "--bindings", &bindings]);
            made["instance"].as_str().unwrap().to_owned()
        });
        (lineage, input, instance.unwrap_or_default(), lock)
    };
    let shop = "(state: PatternState<{title:string}>) => ({heading:state.title})";
    let (_, _, address, _) = make("Shop", shop, Some("Sourdough"));
    let street =
        "(state: PatternState<{shop:InstanceRef<{heading:string}>}>) => ({shop:state.shop})";
    let (_, _, app, lock) = make("Street", street, Some(&address));
    let sign = "(state: PatternState<{shop:InstanceRef<{heading:string}>}>) => ({text:state.shop.heading})";
    let (sign, slot, ..) = make("Sign", sign, None);
    b.app = app;
    let column = &lock["exports"]["active"]["output:entry#Street.shop"];
    let owner = b.home.split('/').next_back().unwrap();
    let mut profile = b.profile(&["shop", "fabric_instantiate", "fabric_bind", "fabric_read"]);
    profile["ceiling"] = json!({"confidentiality":[[{"user":owner}]],"integrity":[]});
    let create = |mut args: Value| {
        args["lineage"] = json!(sign);
        args["root"] = json!(false);
        calls("fabric_instantiate", args)
    };
    let mut first = create(
        json!({"bindings":{},"handles":["{{capture.shop}}"],"references":{(slot.clone()):0}}),
    );
    first["capture"] =
        json!([{"name":"shop","output_of":0,"pointer":format!("/rows/0/fields/{column}")}]);
    let mut read = calls(
        "fabric_read",
        json!({"target":"{{capture.sign}}","query":"text"}),
    );
    read["capture"] = json!([{"name":"sign","output_of":1,"pointer":"/instance"}]);
    let bind = |field: &str, value: &str| {
        let input = slot.parse::<u64>().unwrap();
        calls(
            "fabric_bind",
            json!({"instance":"{{capture.sign}}","input":input,(field):value}),
        )
    };
    let world = World::new(
        vec![
            calls("shop", json!({})),
            first,
            read,
            create(json!({"bindings":{(slot.clone()):address}})),
            bind("binding", &address),
            bind("reference", &address),
            bind("reference", "{{capture.shop}}"),
            says("Done."),
        ],
        profile,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Put up a sign for the bakery.").unwrap();
    let events = c.after_runs(&id, 1);
    assert_eq!(
        states(&events),
        ["ok", "ok", "ok", "failed", "failed", "refused", "ok"],
        "{events:#?}"
    );
    let requests = world.gateway.recorded();
    assert!(String::from_utf8_lossy(&requests[3].body).contains("Sourdough"));
}
