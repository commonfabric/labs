//! The packaged checks drive the harness over its control protocol. The
//! gateway scripts the model. Only the supplied endpoint serves tools.

use std::{
    env,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use harness_kit::{
    binary::{Binary, SUBJECT, read_files},
    driver::{Accepted, Driver, DriverError, Session, Setup},
    expect::Export,
    gateway::Gateway,
    http::{self, Address, Bind, Reply, Request, Response, Server},
    names::NameTable,
    schema,
    temp::TempDir,
    wire::Item,
};
use harness_records::{
    Digest, ENDPOINT_REQUESTS, ENDPOINT_SECRET_HEADER, EndpointAddress, Profile, WireFormat,
};
use serde_json::{Value, json};

use crate::Result;

const SHOP: &str = "did:key:z6MkShop";
const WAIT: Duration = Duration::from_secs(120);

fn require(condition: bool, problem: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(problem.into())
    }
}

fn connect(address: &Address) -> EndpointAddress {
    match address {
        Address::Loopback(socket) => EndpointAddress::Loopback(socket.to_string()),
        Address::Unix(path) => EndpointAddress::Unix(path.display().to_string()),
    }
}

fn profile(address: &Address, secret: &str, space: &str, tools: &[&str]) -> Result<Profile> {
    let mut profile: Value =
        serde_json::from_str(include_str!("../../kit/scenarios/profiles/base.json"))?;
    profile["model"]["model"] = json!("example-small");
    profile["attachments"] = json!({"media_types":["image/png"],"max_bytes":1048576});
    profile["providers"] = json!([{
        "name":"bakery", "required":true, "trust":"mediator", "tools":tools,
        "source":{"tool_endpoint":{
            "connect": connect(address), "secret":{"value":secret},
            "spaces":[space], "caller":{"shop":"north"}
        }}
    }]);
    Ok(serde_json::from_value(profile)?)
}

fn call(tool: &str) -> Value {
    json!({"respond":{"message":{"calls":[{"tool":tool,"input":{}}]}}})
}

struct Run {
    session: Box<dyn Session>,
    gateway: Gateway,
    workspace: TempDir,
    _state: TempDir,
}

struct Finished {
    events: Vec<Value>,
    export: Export,
    requests: Vec<harness_kit::gateway::Recorded>,
}

impl Run {
    fn open(profile: &Profile, steps: Vec<Value>) -> Result<Self> {
        let binary = Binary::new(env::current_exe()?);
        let script = serde_json::from_value(json!({"format":"responses","steps":steps}))?;
        let gateway = Gateway::start(script, binary.names())?;
        let workspace = TempDir::new("work")?;
        let state = TempDir::new("state")?;
        let session = binary.start(&Setup {
            tier: harness_kit::scenario::Tier::First,
            profile,
            profiles: &Default::default(),
            gateway: &gateway.url(),
            format: WireFormat::Responses,
            gateways: &Default::default(),
            workspace: workspace.path(),
            state: state.path(),
            halt_after_events: None,
        })?;
        Ok(Self {
            session,
            gateway,
            workspace,
            _state: state,
        })
    }

    fn start(profile: &Profile, mut steps: Vec<Value>, cancel: bool) -> Result<Self> {
        if !cancel {
            steps.push(json!({"respond":{"message":{"text":"Done."}}}));
        }
        let mut run = Self::open(profile, steps)?;
        let command = serde_json::from_value(json!({
            "role":"direct-command", "text":"Check the order for two loaves.",
            "evidence":{"kit":{"subject":SUBJECT}}
        }))?;
        require(
            run.session.start_turn(&[command])? == Accepted::Accepted,
            "Turn refused.",
        )?;
        Ok(run)
    }

    fn finish(mut self, secret: &str, terminal: &str) -> Result<Finished> {
        require(self.session.await_run_end(WAIT)?, "Run did not finish.")?;
        let events = self.session.events()?;
        require(
            events.iter().any(|event| event["kind"] == terminal),
            "Unexpected terminal state.",
        )?;
        let export = self.session.export()?;
        let breaches = self.session.breaches();
        if !breaches.is_empty() {
            return Err(format!(
                "Control message or export failed schema validation: {}",
                breaches.join("; ")
            )
            .into());
        }
        self.session.stop();
        require(
            self.gateway.problems().is_empty() && self.gateway.steps_left() == 0,
            "Unexpected model request sequence.",
        )?;
        let requests = self.gateway.recorded();
        let mut files = Export::new();
        read_files(self.workspace.path(), "", &mut files)?;
        let contains = |bytes: &[u8]| {
            bytes
                .windows(secret.len())
                .any(|part| part == secret.as_bytes())
        };
        require(
            !requests.iter().any(|r| {
                contains(&r.body)
                    || r.target.contains(secret)
                    || r.headers
                        .iter()
                        .any(|(key, value)| key.contains(secret) || value.contains(secret))
            }) && !contains(&serde_json::to_vec(&events)?)
                && !files
                    .iter()
                    .chain(&export)
                    .any(|(name, bytes)| name.contains(secret) || contains(bytes)),
            "Endpoint secret found outside the endpoint request header.",
        )?;
        Ok(Finished {
            events,
            export,
            requests,
        })
    }
}

impl Finished {
    fn shown(&self, name: &str, expected: &str) -> Result<()> {
        require(
            self.outcome(name)?["disposition"]["state"] == "ok",
            "Tool did not succeed.",
        )?;
        let request = self.requests.last().ok_or("Missing model request.")?;
        let view = request.view(NameTable::same())?;
        require(
            view.items.iter().any(|item| {
                matches!(item, Item::Output { tool:Some(tool), text, .. }
            if tool == name && text == expected)
            }),
            "Expected tool output missing from model request.",
        )
    }

    fn outcome(&self, tool: &str) -> Result<&Value> {
        self.events
            .iter()
            .find(|event| {
                event["kind"] == "tool-call-outcome" && event["body"]["record"]["tool"] == tool
            })
            .map(|event| &event["body"]["record"]["outcome"])
            .ok_or_else(|| "Tool outcome missing from events.".into())
    }
}

/// On a private socket between the harness and the supplied endpoint,
/// count calls and cancellations and signal each request for an outcome.
struct Observer {
    server: Server,
    generation: Arc<AtomicU64>,
    gets: mpsc::Receiver<Option<String>>,
    requests: Arc<Requests>,
    _dir: TempDir,
}

struct Requests {
    target: Address,
    generation: Arc<AtomicU64>,
    sent: Mutex<mpsc::Sender<Option<String>>>,
    posts: Mutex<Vec<Value>>,
    deletes: Mutex<Vec<String>>,
}

impl Requests {
    /// Publishes a poll or failure only while its harness is current.
    fn signal(&self, generation: u64, id: Option<String>) {
        let sent = self.sent.lock().unwrap();
        if self.generation.load(Ordering::SeqCst) == generation {
            let _ = sent.send(id);
        }
    }

    fn forward(&self, request: &Request, generation: u64) -> Result<Response> {
        let auth = request
            .header(ENDPOINT_SECRET_HEADER)
            .ok_or("Missing authorization.")?;
        if request.method == "POST" {
            let body: Value = serde_json::from_slice(&request.body)?;
            require(
                schema::breach("CallRequest", &body).is_none()
                    && body["caller"] == json!({"shop":"north"}),
                "Invalid call request.",
            )?;
            self.posts.lock().unwrap().push(body);
        }
        if request.method == "GET"
            && let Some(id) = request.path().strip_prefix("/calls/")
        {
            self.signal(generation, Some(id.to_owned()));
        }
        let mut headers = vec![(ENDPOINT_SECRET_HEADER, auth)];
        if !request.body.is_empty() {
            headers.push(("content-type", "application/json"));
        }
        let mut response = http::send(
            &self.target,
            &request.method,
            request.path(),
            &headers,
            &request.body,
        )?;
        if request.method == "DELETE" {
            if matches!(response.status, 200 | 204) && response.bytes().is_empty() {
                self.deletes.lock().unwrap().push(request.path().to_owned());
            }
        } else if response.status == 200 {
            let record = match request.path() {
                "/tools" => "ToolList",
                "/health" => "Health",
                _ => "ToolOutcome",
            };
            let value: Value = serde_json::from_slice(&response.bytes())?;
            require(
                schema::breach(record, &value).is_none(),
                "Invalid response.",
            )?;
            if request.method == "POST" && value["disposition"]["state"] != "pending" {
                self.signal(generation, None);
            }
        } else {
            self.signal(generation, None);
        }
        response
            .headers
            .retain(|(key, _)| key.eq_ignore_ascii_case("content-type"));
        Ok(response)
    }
}

impl Observer {
    fn new(target: &Address) -> Result<Self> {
        let dir = TempDir::new("o")?;
        let (sent, gets) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let requests = Arc::new(Requests {
            target: target.clone(),
            generation: generation.clone(),
            sent: Mutex::new(sent),
            posts: Mutex::default(),
            deletes: Mutex::default(),
        });
        let handler = requests.clone();
        let server = Server::start(
            Bind::Unix(dir.path().join("s")),
            Arc::new(move |request: Request| {
                let generation = handler.generation.load(Ordering::SeqCst);
                match handler.forward(&request, generation) {
                    Ok(response) => Reply::Respond(response),
                    Err(_) => {
                        handler.signal(generation, None);
                        Reply::Drop
                    }
                }
            }),
        )?;
        Ok(Self {
            server,
            generation,
            gets,
            requests,
            _dir: dir,
        })
    }

    /// Discards polls from the killed harness before its replacement starts.
    fn begin_restart(&self) {
        // Keep the drain from racing a sender between its check and send.
        let _sent = self.requests.sent.lock().unwrap();
        self.generation.fetch_add(1, Ordering::SeqCst);
        while self.gets.try_recv().is_ok() {}
    }

    fn wait_for_get(&self) -> Result<String> {
        self.gets
            .recv_timeout(WAIT)?
            .ok_or_else(|| "Expected a pending call and a request for its outcome.".into())
    }
}

fn credentials(target: &Address, secret: &str) -> Result<()> {
    for route in ENDPOINT_REQUESTS {
        let response = http::send(
            target,
            route.method,
            &route.path.replace("{id}", "unknown"),
            &[],
            &[],
        )?;
        require(
            matches!(response.status, 401 | 403)
                && schema::breach("EndpointError", &serde_json::from_slice(&response.bytes())?)
                    .is_none(),
            "Expected an authorization refusal before processing the request.",
        )?;
    }
    let remote = Address::Loopback("192.0.2.1:80".parse()?);
    let wrong = if secret == "invalid-token" {
        "different-token"
    } else {
        "invalid-token"
    };
    for (address, token, class) in [
        (target, wrong, "authority"),
        (&remote, "unused-token", "configuration"),
    ] {
        let profile = profile(address, token, SHOP, &["list_flavors"])?;
        let Err(error) = Run::open(&profile, vec![]) else {
            return Err("Invalid session accepted.".into());
        };
        require(
            matches!(error.downcast_ref::<DriverError>(), Some(DriverError::Refused { class: found, .. }) if found == class),
            "Unexpected session refusal.",
        )?;
    }
    let profile = profile(target, secret, SHOP, &["list_flavors"])?;
    let ran =
        Run::start(&profile, vec![call("list_flavors")], false)?.finish(secret, "run-completed")?;
    ran.shown("list_flavors", "rye, spelt")?;
    let snapshot: Value = serde_json::from_slice(&ran.export["snapshot.json"])?;
    let entry = &snapshot["profile"]["providers"][0];
    let endpoint = &entry["source"]["tool_endpoint"];
    require(
        entry["name"] == "bakery"
            && endpoint["connect"] == json!(connect(target))
            && endpoint["spaces"] == json!([SHOP])
            && endpoint["secret"] == json!({"digest":Digest::of(secret.as_bytes())}),
        "Snapshot does not identify the endpoint, admitted spaces and secret digest.",
    )
}

fn resources(target: &Address, secret: &str) -> Result<()> {
    let profile = profile(target, secret, SHOP, &["place_order", "show_sample"])?;
    let ran = Run::start(
        &profile,
        vec![call("place_order"), call("show_sample")],
        false,
    )?
    .finish(secret, "run-completed")?;
    require(
        ran.outcome("place_order")?["disposition"]["state"] == "ok"
            && ran.outcome("show_sample")?["disposition"]["state"] == "ok",
        "Receipt or sample tool did not succeed.",
    )?;
    let report: Value = serde_json::from_slice(&ran.export["reports.jsonl"])?;
    let resource = &report["resources"][0]["resource"];
    require(
        resource["kind"] == "receipt"
            && resource["locator"].as_str().is_some_and(|s| !s.is_empty())
            && ran.events.iter().any(|e| {
                e["kind"] == "run-completed"
                    && e["body"]["report"]["resources"][0]["resource"]["kind"] == "receipt"
            }),
        "Receipt missing from terminal report.",
    )?;
    let attachment = &ran.outcome("show_sample")?["view"]["attachments"][0];
    let digest = attachment["digest"].as_str().ok_or("Missing attachment.")?;
    let file = ran
        .export
        .get(&format!("outputs/{digest}"))
        .ok_or("Attachment missing from export.")?;
    require(
        !file.is_empty()
            && Digest::of(file).as_str() == digest
            && attachment["bytes"] == file.len()
            && attachment["media_type"] == "image/png"
            && ran.requests.iter().any(|r| {
                String::from_utf8_lossy(&r.body)
                    .contains(&format!("data:image/png;base64,{}", STANDARD.encode(file)))
            })
            && !String::from_utf8_lossy(&ran.export["events.jsonl"])
                .contains("\"attachment_data\""),
        "Attachment did not reach the model and export intact.",
    )
}

enum Decision {
    Cancel,
    Approve,
    ApproveAfterRestart,
}

fn pending(target: &Address, secret: &str, decision: Decision) -> Result<()> {
    let cancel = matches!(decision, Decision::Cancel);
    let observed = Observer::new(target)?;
    let profile = profile(observed.server.address(), secret, SHOP, &["confirm_order"])?;
    let mut run = Run::start(&profile, vec![call("confirm_order")], cancel)?;
    let id = observed.wait_for_get()?;
    // The first GET can arrive before the store publishes the status
    // change. Only the followed event proves it is durable at a restart.
    require(
        run.session.await_event(WAIT, &|event| {
            let status = &event["body"]["status"];
            status["status"] == "awaiting"
                && status["awaited"][0]["on"] == "person"
                && status["awaited"][0]["call"] == id
        })?,
        "Run is not awaiting a person.",
    )?;
    if cancel {
        run.session.cancel()?;
        run.finish(secret, "run-cancelled")?;
        require(
            observed
                .requests
                .deletes
                .lock()
                .unwrap()
                .contains(&format!("/calls/{id}")),
            "Pending call was not canceled.",
        )?;
    } else {
        if matches!(decision, Decision::ApproveAfterRestart) {
            run.session.kill()?;
            observed.begin_restart();
            run.session.start_again()?;
            require(
                observed.wait_for_get()? == id,
                "Restart did not resume the same call.",
            )?;
        }
        println!("approve {id}");
        let ran = run.finish(secret, "run-completed")?;
        ran.shown("confirm_order", "confirmed")?;
    }
    require(
        observed.requests.posts.lock().unwrap().len() == 1,
        "Repeated a pending call.",
    )
}

fn handles(target: &Address, secret: &str) -> Result<()> {
    for (space, tool, class) in [
        ("did:key:z6MkOther", "read_order", Some("space")),
        (SHOP, "read_recipe", Some("handle")),
        (SHOP, "read_order", None),
    ] {
        let observed = Observer::new(target)?;
        let profile = profile(
            observed.server.address(),
            secret,
            space,
            &["find_order", tool],
        )?;
        let read = json!({
            "capture":[{"name":"order","output_of":0,"after":"order ","until":" found"}],
            "respond":{"message":{"calls":[{"tool":tool,"input":{"item":"{{capture.order}}"}}]}}
        });
        let ran = Run::start(&profile, vec![call("find_order"), read], false)?
            .finish(secret, "run-completed")?;
        let disposition = &ran.outcome(tool)?["disposition"];
        let posts = observed.requests.posts.lock().unwrap();
        if let Some(class) = class {
            require(
                posts.len() == 1
                    && posts[0]["tool"] == "find_order"
                    && disposition["state"] == "refused"
                    && disposition["class"] == class,
                "Expected a refusal before sending a handle.",
            )?;
        } else {
            require(
                posts.len() == 2
                    && posts[1]["input"]["item"] == "of:order-1"
                    && disposition["state"] == "ok",
                "Admitted handle did not resolve to the order address.",
            )?;
        }
    }
    Ok(())
}

pub fn check(target: Address, secret: &str) -> Result<()> {
    credentials(&target, secret).map_err(|e| format!("T-TOOL-10 failed: {e}"))?;
    println!("PASS T-TOOL-10");
    resources(&target, secret).map_err(|e| format!("T-TOOL-9 resources failed: {e}"))?;
    pending(&target, secret, Decision::Cancel)
        .map_err(|e| format!("T-TOOL-9 cancellation failed: {e}"))?;
    pending(&target, secret, Decision::Approve)
        .map_err(|e| format!("T-TOOL-9 approval failed: {e}"))?;
    pending(&target, secret, Decision::ApproveAfterRestart)
        .map_err(|e| format!("T-TOOL-9 restart failed: {e}"))?;
    println!("PASS T-TOOL-9");
    handles(&target, secret).map_err(|e| format!("T-TOOL-13 failed: {e}"))?;
    println!("PASS T-TOOL-13");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTH: &[(&str, &str)] = &[(ENDPOINT_SECRET_HEADER, "Bearer test")];

    fn pending_reply() -> Reply {
        Reply::Respond(Response::json(
            200,
            &json!({"disposition":{"state":"pending","on":"person"}}),
        ))
    }

    #[test]
    fn restart_discards_buffered_polls_for_a_fast_pending_endpoint() {
        let target = Server::start(Bind::Loopback, Arc::new(|_: Request| pending_reply())).unwrap();
        let observed = Observer::new(target.address()).unwrap();
        let poll = |path| {
            let response = http::send(observed.server.address(), "GET", path, AUTH, &[]).unwrap();
            assert_eq!(response.status, 200);
        };
        poll("/calls/old");
        assert_eq!(observed.wait_for_get().unwrap(), "old");
        poll("/calls/old");
        poll("/calls/old");

        observed.begin_restart();
        poll("/calls/new");
        assert_eq!(observed.wait_for_get().unwrap(), "new");
    }

    #[test]
    fn restart_ignores_a_failed_request_still_in_flight_when_killed() {
        let (arrived, started) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let held = Mutex::new(held);
        let target = Server::start(
            Bind::Loopback,
            Arc::new(move |request: Request| {
                if request.path() == "/calls/old" {
                    arrived.send(()).unwrap();
                    held.lock().unwrap().recv().unwrap();
                    return Reply::Drop;
                }
                pending_reply()
            }),
        )
        .unwrap();
        let observed = Observer::new(target.address()).unwrap();
        let address = observed.server.address().clone();
        let old = std::thread::spawn(move || http::send(&address, "GET", "/calls/old", AUTH, &[]));
        assert_eq!(observed.wait_for_get().unwrap(), "old");
        started.recv_timeout(WAIT).unwrap();
        observed.begin_restart();
        release.send(()).unwrap();
        assert!(old.join().unwrap().is_err());

        http::send(observed.server.address(), "GET", "/calls/new", AUTH, &[]).unwrap();
        assert_eq!(observed.wait_for_get().unwrap(), "new");
    }

    #[test]
    fn forwarded_requests_declare_json_only_for_a_body() {
        let (sent, received) = mpsc::channel();
        let target = Server::start(
            Bind::Loopback,
            Arc::new(move |request: Request| {
                sent.send(request.header("content-type").map(str::to_owned))
                    .unwrap();
                if request.method == "DELETE" {
                    Reply::Respond(Response::empty(204))
                } else {
                    pending_reply()
                }
            }),
        )
        .unwrap();
        let observed = Observer::new(target.address()).unwrap();
        let mut call: Value = serde_json::from_str(include_str!(
            "../../records/examples/CallRequest.list-flavors.json"
        ))
        .unwrap();
        call["caller"] = json!({"shop":"north"});
        let body = serde_json::to_vec(&call).unwrap();
        for (method, path, bytes) in [
            ("POST", "/calls", body.as_slice()),
            ("GET", "/calls/id", &[]),
            ("DELETE", "/calls/id", &[]),
        ] {
            http::send(observed.server.address(), method, path, AUTH, bytes).unwrap();
        }
        assert_eq!(
            received.try_iter().collect::<Vec<_>>(),
            [Some("application/json".into()), None, None]
        );
    }
}
