//! T-TOOL-17 through the binary, the scripted model gateway and the
//! independently verifying loopback index.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{fs, os::unix::fs::symlink, path::Path};

use commonfabric_core_identity::SigningKey;
use harness_kit::{
    http::{self, Response},
    pattern_index::PatternIndex,
    temp::TempDir,
    wire::{Item, RequestView},
};
use serde_json::{Value, json};

use support::*;

fn docs(root: &Path) -> Value {
    json!({"name":"manual","required":true,"tools":["search_docs"],"trust":"mediator",
        "default_label":{"confidentiality":[],"integrity":[]},
        "source":{"built_in":{"provider":"knowledge","settings":{"roots":[root]}}}})
}

fn index(dir: &TempDir, server: &PatternIndex) -> Value {
    let identity = dir.path().join("agent");
    fs::write(&identity, [7; 32]).unwrap();
    json!({"name":"catalog","required":true,"trust":"labeled-by-origin",
        "destination":{"kind":"tool-endpoint"},"mediator":"index",
        "tools":["search_patterns","read_pattern_source","record_pattern_feedback"],
        "default_label":{"confidentiality":[],"integrity":[]},
        "source":{"built_in":{"provider":"knowledge","settings":{"endpoint":server.url(),"identity":identity}}}})
}

fn stand_in() -> PatternIndex {
    PatternIndex::start(SigningKey::from_seed(&[7; 32]).did().clone(), |body| {
        let value = match body["tool"].as_str() {
            Some("search_patterns") if body["input"]["query"] == "bread" => {
                json!({"patterns":[{"id":"private-id-73","title":"Rye bread"}]})
            }
            Some("read_pattern_source") if body["input"]["pattern"] == "private-id-73" => {
                json!({"source":"export const rye = 1;"})
            }
            Some("record_pattern_feedback")
                if body["input"] == json!({"pattern":"private-id-73","feedback":"Useful"}) =>
            {
                json!({"recorded":true})
            }
            _ => return Response::empty(400),
        };
        Response::json(200, &value)
    })
    .unwrap()
}

fn turn(world: &World) -> Vec<Value> {
    let mut serving = world.serve();
    let client = &mut serving.client;
    let id = client.open(None).unwrap().session;
    client.order(&id, "Check the bakery.").unwrap();
    let events = client.after_runs(&id, 1);
    assert_eq!(
        events.last().unwrap()["kind"],
        "run-completed",
        "{events:#?}"
    );
    events
}

fn requests(world: &World, count: usize) -> Vec<RequestView> {
    let requests = world.gateway.recorded();
    assert_eq!(requests.len(), count);
    assert!(
        world.gateway.problems().is_empty(),
        "{:?}",
        world.gateway.problems()
    );
    requests
        .iter()
        .map(|r| r.view(world.gateway.names()).unwrap())
        .collect()
}

fn output(request: &RequestView, name: &str) -> Value {
    request
        .items
        .iter()
        .find_map(|item| match item {
            Item::Output {
                tool: Some(tool),
                text,
                ..
            } if tool == name => Some(serde_json::from_str(text).unwrap()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("No output from {name} in {request:?}"))
}

fn search() -> Value {
    calls("search_patterns", json!({"query":"bread"}))
}

#[test]
fn t_tool_17_only_the_sessions_requests_reach_the_gateway_and_the_search_is_signed_once() {
    let dir = TempDir::new("docs").unwrap();
    let root = dir.path().join("manual");
    fs::create_dir_all(root.join("dough")).unwrap();
    fs::write(root.join("dough/rye.md"), "Mix.\nBread needs rest.").unwrap();
    let secret = dir.path().join("outside.md");
    fs::write(&secret, "Bread outside the corpus").unwrap();
    symlink(&secret, root.join("link.md")).unwrap();
    symlink(dir.path(), root.join("escape")).unwrap();
    let server = stand_in();
    let world = World::new(
        vec![
            calls("search_docs", json!({"query":"bread"})),
            search(),
            says("Found."),
        ],
        json!({"providers":[docs(&root),index(&dir,&server)]}),
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let id = client.open(None).unwrap().session;
    client.say(&id, "Find bread.").unwrap();
    let events = client.after_runs(&id, 1);
    let export = client.export(&id, &world.export_directory("search"));
    let stored = std::str::from_utf8(&export["events.jsonl"]).unwrap();
    let indexed = stored
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|event| event["body"]["record"]["tool"] == "search_patterns")
        .unwrap();
    let ingest = &indexed["labels"]["event"]["integrity"][0]["external_ingest"];
    assert_eq!(ingest["url"], server.url());
    let response = json!({"patterns":[{"id":"private-id-73","title":"Rye bread"}]});
    let hash = harness_records::Digest::of(response.to_string().as_bytes());
    assert_eq!(ingest["value_digest"], format!("sha256:{}", hash.as_str()));
    let seen = requests(&world, 3);
    assert_eq!(
        output(&seen[1], "search_docs"),
        json!({"passages":[{"document":"1/dough/rye.md","line":2,"quoted":"Bread needs rest."}]})
    );
    let result = output(&seen[2], "search_patterns");
    assert_eq!(result["patterns"][0]["title"], "Rye bread");
    assert!(
        result["patterns"][0]["pattern"]
            .as_str()
            .unwrap()
            .starts_with("h_")
    );
    assert!(!seen[2].texts().join("").contains("private-id-73"));
    let recorded = server.recorded();
    assert_eq!(recorded.len(), 1);
    let request = &recorded[0];
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    let record = events
        .iter()
        .find(|e| {
            e["kind"] == "tool-call-outcome" && e["body"]["record"]["tool"] == "search_patterns"
        })
        .unwrap();
    assert_eq!(
        body,
        json!({"call":record["body"]["record"]["call"],"tool":"search_patterns","input":{"query":"bread"}})
    );

    // Mutating the query after signing must invalidate the proof.
    let mut changed = body;
    changed["input"]["query"] = json!("cake");
    let refused = http::send(
        server.address(),
        "POST",
        "/index",
        &[
            ("x-agent", request.header("x-agent").unwrap()),
            ("x-signature", request.header("x-signature").unwrap()),
        ],
        &serde_json::to_vec(&changed).unwrap(),
    )
    .unwrap();
    assert_eq!(refused.status, 401);
}

#[test]
fn t_tool_17_only_a_returned_handle_can_read_source_and_record_feedback() {
    let dir = TempDir::new("feedback").unwrap();
    let server = stand_in();
    let mut read = calls(
        "read_pattern_source",
        json!({"pattern":"{{capture.bread}}"}),
    );
    read["capture"] = json!([{"name":"bread","output_of":0,"pointer":"/patterns/0/pattern"}]);
    let world = World::new(
        vec![
            search(),
            read,
            calls(
                "record_pattern_feedback",
                json!({"pattern":"{{capture.bread}}","feedback":"Useful"}),
            ),
            calls("read_pattern_source", json!({"pattern":"made-up"})),
            says("Done."),
        ],
        json!({"providers":[index(&dir,&server)]}),
    );
    turn(&world);
    let seen = requests(&world, 5);
    assert_eq!(
        output(&seen[2], "read_pattern_source"),
        json!({"quoted":"export const rye = 1;"})
    );
    assert_eq!(
        output(&seen[3], "record_pattern_feedback"),
        json!({"recorded":true})
    );
    assert_eq!(server.recorded().len(), 3);
}

#[test]
fn t_tool_17_a_different_signer_is_refused_without_returning_index_content() {
    let dir = TempDir::new("refused").unwrap();
    let server = stand_in();
    let entry = index(&dir, &server);
    fs::write(dir.path().join("agent"), [8; 32]).unwrap();
    let world = World::new(
        vec![search(), says("Denied.")],
        json!({"providers":[entry]}),
    );
    turn(&world);
    let seen = requests(&world, 2);
    let result = output(&seen[1], "search_patterns");
    assert_eq!(result["outcome"], "refused");
    assert_eq!(result["class"], "authority");
    assert_eq!(server.recorded().len(), 1);
}

#[test]
fn t_tool_17_research_uses_only_the_childs_tools_records_and_request_budget() {
    let dir = TempDir::new("research").unwrap();
    fs::write(dir.path().join("recipe.md"), "Bread for the tasters").unwrap();
    let world = World::new(
        vec![
            calls(
                "delegate",
                json!({"profile":"research","goal":"Find bread."}),
            ),
            calls("search_docs", json!({"query":"bread"})),
            says("The child stopped."),
        ],
        json!({"loop_tools":["delegate","finish"],"child_profiles":["research"]}),
    );
    let mut child = world.profile.clone();
    child.loop_tools.clear();
    child.child_profiles.clear();
    child.limits.model_requests = 1;
    child.providers = vec![serde_json::from_value(docs(dir.path())).unwrap()];
    world.write_named(&[("main", &world.profile), ("research", &child)]);
    let mut serving = world.serve();
    let client = &mut serving.client;
    let id = client.open(None).unwrap().session;
    client.say(&id, "Consult the researcher.").unwrap();
    let events = client.after_runs(&id, 1);
    let child = &events.last().unwrap()["body"]["report"]["children"][0];
    assert_eq!(child["profile"], "research", "{events:#?}");
    assert_ne!(child["session"], json!(id));
    assert_eq!(child["state"], "failed");
    let seen = requests(&world, 3);
    assert_eq!(seen[1].tool_names(), ["search_docs"]);
    assert!(!seen[0].tool_names().contains(&"search_docs"));
    assert!(!seen[2].texts().join("").contains("Bread for the tasters"));
    let export = client.export(&id, &world.export_directory("research"));
    let log = format!(
        "children/{}/events.jsonl",
        child["records"].as_str().unwrap()
    );
    let records = std::str::from_utf8(&export[&log]).unwrap();
    assert!(records.contains("Bread for the tasters"), "{records}");
    let terminal: Value = serde_json::from_str(records.lines().last().unwrap()).unwrap();
    assert_eq!(
        terminal["body"]["report"]["outcome"]["failure"]["limit"],
        "model-requests"
    );
    assert!(
        !std::str::from_utf8(&export["events.jsonl"])
            .unwrap()
            .contains("Bread for the tasters")
    );
}

#[test]
fn t_tool_17_a_private_corpus_is_withheld_above_the_ceiling() {
    let dir = TempDir::new("private").unwrap();
    fs::write(dir.path().join("bread.md"), "Bread costs seven.").unwrap();
    let mut entry = docs(dir.path());
    entry["default_label"]["confidentiality"] = json!([[{"user":"baker"}]]);
    let world = World::new(
        vec![
            calls("search_docs", json!({"query":"bread"})),
            says("Withheld."),
        ],
        json!({"providers":[entry]}),
    );
    let events = turn(&world);
    let seen = requests(&world, 2);
    assert!(!seen[1].texts().join("").contains("Bread costs seven."));
    assert!(
        events
            .iter()
            .any(|e| e["body"]["record"]["outcome"]["disposition"]["state"] == "withheld")
    );
}

#[test]
fn t_tool_17_bad_index_responses_are_bounded_and_never_become_model_text() {
    let dir = TempDir::new("invalid").unwrap();
    let server = PatternIndex::start(SigningKey::from_seed(&[7; 32]).did().clone(), |body| {
        match body["input"]["query"].as_str().unwrap() {
            "many" => Response::json(
                200,
                &json!({"patterns":vec![json!({"id":"1","title":"untrusted"});11]}),
            ),
            "large" => Response {
                status: 200,
                headers: vec![],
                body: http::Body::Chunks(vec![
                    vec![b' '; 131072],
                    vec![b' '; 131072],
                    br#"{"patterns":[]}"#.to_vec(),
                ]),
            },
            "forged" => Response::json(200, &json!({"patterns":[],"label":"untrusted"})),
            _ => Response::json(504, &json!({"detail":"untrusted"})),
        }
    })
    .unwrap();
    let mut steps: Vec<_> = ["many", "large", "forged", "timeout"]
        .into_iter()
        .map(|query| calls("search_patterns", json!({"query":query})))
        .collect();
    steps.push(says("Stopped."));
    let world = World::new(steps, json!({"providers":[index(&dir,&server)]}));
    let events = turn(&world);
    let seen = requests(&world, 5);
    assert!(!seen[4].texts().join("").contains("untrusted"));
    let classes: Vec<_> = events
        .iter()
        .filter_map(|e| e["body"]["record"]["outcome"]["disposition"]["class"].as_str())
        .collect();
    assert_eq!(classes, ["fault", "fault", "fault", "timeout"]);
    assert_eq!(server.recorded().len(), 4);
}

#[test]
fn t_tool_17_a_child_with_a_wider_request_budget_refuses_the_parent_before_any_request() {
    let dir = TempDir::new("wide").unwrap();
    let world = World::new(
        vec![says("Unexpected.")],
        json!({"child_profiles":["research"],"loop_tools":["delegate"]}),
    );
    let mut child = world.profile.clone();
    child.child_profiles.clear();
    child.loop_tools.clear();
    child.providers = vec![serde_json::from_value(docs(dir.path())).unwrap()];
    child.limits.model_requests += 1;
    world.write_named(&[("main", &world.profile), ("research", &child)]);
    let error = world.serve().client.open(None).unwrap_err();
    assert_eq!(
        error.field.as_deref(),
        Some("child_profiles.research.limits.model_requests")
    );
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn t_tool_17_private_research_returns_to_the_parent_but_cannot_flow_to_the_public_index() {
    let dir = TempDir::new("research").unwrap();
    let root = dir.path().join("manual");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("recipe.md"), "Bread needs four hours.").unwrap();
    let server = stand_in();
    let label = json!({"confidentiality":[[{"user":"baker"}]],"integrity":[]});
    let world = World::new(
        vec![
            calls(
                "delegate",
                json!({"profile":"research","goal":"Find bread."}),
            ),
            calls("search_docs", json!({"query":"bread"})),
            says("Allow half a day."),
            search(),
            says("Kept private."),
        ],
        json!({"loop_tools":["delegate","finish"],"child_profiles":["research"],
            "providers":[index(&dir,&server)], "ceiling":label}),
    );
    let mut child = world.profile.clone();
    child.loop_tools.clear();
    child.child_profiles.clear();
    child.limits.model_requests = 2;
    let mut manual = docs(&root);
    manual["default_label"] = label;
    child.providers = vec![serde_json::from_value(manual).unwrap()];
    world.write_named(&[("main", &world.profile), ("research", &child)]);
    turn(&world);
    let seen = requests(&world, 5);
    assert_eq!(seen[1].tool_names(), ["search_docs"]);
    assert!(seen[2].texts().join("").contains("Bread needs four hours."));
    let parent = seen[3].texts().join("");
    assert!(parent.contains("Allow half a day."));
    assert!(!parent.contains("Bread needs four hours."));
    assert_eq!(output(&seen[4], "search_patterns")["class"], "destination");
    assert!(server.recorded().is_empty());
}
