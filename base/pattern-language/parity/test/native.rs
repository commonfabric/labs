//! Runs a trace against the server's mounted-listener harness. The installer
//! resolves named bootstrap rows against the native compiler's fresh lock.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../../../runtime/core/tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "../../../../runtime/core/server/tests/support/gesture.rs"]
mod gesture;
#[allow(dead_code)]
#[path = "../../../../runtime/core/server/tests/support/bundle.rs"]
mod installation;
#[allow(dead_code)]
#[path = "../../../../runtime/core/server/tests/support/socket.rs"]
mod socket;

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::protocol::Outcome;
use gesture::{Harness, on};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Trace {
    entry: String,
    modules: BTreeMap<String, String>,
    #[serde(default)]
    seeds: Vec<Value>,
    profile: Option<String>,
    signers: Vec<u8>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    actor: usize,
    tag: String,
    event: String,
    text: Option<String>,
    index: Option<usize>,
    detail: Option<Value>,
    refuse_as: Option<usize>,
}

mod bundle {
    pub use super::installation::serve_linked;
    use super::*;
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_server::{HostResult, auth::Auth};
    use std::{net::SocketAddr, path::Path};
    use tokio::{sync::oneshot, task::JoinHandle};

    tokio::task_local! {pub static BOOTSTRAP: Value;}
    pub static ADDRESS: std::sync::OnceLock<SocketAddr> = std::sync::OnceLock::new();

    pub fn singleton_inputs(lock: &PlanLock) -> Vec<[u32; 3]> {
        let mut bindings = vec![];
        for (name, &relation) in &lock.relations.active {
            let Some((pattern, scope)) = name.split_once('/') else {
                continue;
            };
            if !matches!(scope, "PerSession" | "PerUser" | "PerSpace") {
                continue;
            }
            for (field, &id) in &lock.fields[&relation].active {
                for kind in ["input", "state"] {
                    if let Some(&key) = lock
                        .exports
                        .active
                        .get(&format!("{kind}:{pattern}.{field}"))
                    {
                        bindings.push([key, relation, id]);
                    }
                }
            }
        }
        bindings
    }

    pub async fn serve(
        root: &Path,
        mut config: Value,
        auth: Auth,
    ) -> (SocketAddr, oneshot::Sender<()>, JoinHandle<HostResult<()>>) {
        config["bootstrap"] = BOOTSTRAP.with(Clone::clone);
        // Native links share the root lineage. PlanAssets follows their hashes.
        config["spaces"][0]["libraries"] = json!([]);
        let service = installation::serve(root, config, auth).await;
        ADDRESS.set(service.0).unwrap();
        service
    }
}

fn bootstrap(compiled: &CompiledPlan, seeds: Vec<Value>) -> Value {
    let lock = &compiled.updated_lock;
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let mut members = BTreeMap::new();
    let mut inputs = bundle::singleton_inputs(lock);
    let mut unbound = std::collections::BTreeSet::new();
    inputs.retain(|&[id, relation, field]| {
        if !lock
            .relations
            .active
            .iter()
            .any(|(k, &r)| r == relation && k.starts_with(&format!("{}/", compiled.root)))
        {
            return false;
        }
        let Some(def) = plan.inputs.get(&InputId(id)) else {
            return false;
        };
        if let TypeDef::Reference {
            kind: RefKind::Members { interface },
        } = plan.types[def.ty.0 as usize]
        {
            let contract = plan
                .interface
                .requires
                .get(&interface)
                .or_else(|| plan.interface.provides.get(&interface))
                .unwrap();
            let order = contract.outputs.keys().next().unwrap();
            unbound.insert((relation, field));
            members.insert(id, json!({"collection":vec![id as u8;32],"order":order.0}));
            return false;
        }
        if def.wish.is_some() {
            unbound.insert((relation, field));
        }
        true
    });
    let relation = |path: &str| {
        let sep = if path.starts_with('/') { "" } else { "." };
        lock.relations.active[&format!("{}{sep}{path}", compiled.root)]
    };
    inputs.retain(|&[_, r, f]| !unbound.contains(&(r, f)));
    let rows: Vec<_> = seeds
        .into_iter()
        .map(|mut row| {
            let r = relation(row["relation"].as_str().unwrap());
            let fields = &lock.fields[&r].active;
            row["relation"] = json!(r);
            if let Some(signer) = row["subject"].as_u64() {
                row["subject"] = json!(socket::key(signer as u8).did().to_string());
            }
            if let Some(names) = row.get_mut("attest").and_then(Value::as_array_mut) {
                for name in names {
                    *name = json!(fields[name.as_str().unwrap()]);
                }
            }
            let mut values = BTreeMap::new();
            for (name, value) in row["fields"].as_object_mut().unwrap() {
                if let Some(path) = value["row"].as_str() {
                    *value = json!({"row":relation(path)});
                }
                values.insert(fields[name], value.take());
            }
            row["fields"] = json!(values);
            row
        })
        .collect();
    json!({"inputs":inputs,"rows":rows,"members":members})
}

fn snapshot(app: &Harness, n: usize) -> Value {
    let view = app.view(n);
    let mut result = BTreeMap::new();
    for tag in [
        "div",
        "button",
        "p",
        "li",
        "strong",
        "h2",
        "cf-input",
        "cf-textarea",
        "article",
        "cf-markdown",
        "span",
    ] {
        let values: Vec<_> = view
            .all(tag)
            .map(|e| json!({"text":e.text,"value":e.value}))
            .collect();
        result.insert(tag, values);
    }
    json!(result)
}

#[tokio::main(worker_threads = 2)]
async fn main() {
    let trace: Trace = serde_json::from_reader(std::io::stdin()).unwrap();
    let compiled = match compile_in_process(&CompileRequest {
        entry: trace.entry,
        modules: trace.modules,
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }) {
        CompileResponse::Analyzed {
            executable: Some(p),
            ..
        } => *p,
        other => panic!("Rewrite compilation failed: {other:?}"),
    };
    let config = bootstrap(&compiled, trace.seeds);
    let home = trace.profile.as_deref().map(gesture::compile);
    let hash = PlanHash(compiled.plan_hash);
    let root = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let mut app = bundle::BOOTSTRAP
        .scope(
            config,
            Harness::with_home(compiled, &trace.signers, home.as_ref(), false),
        )
        .await;
    // Each workload admits its configured signers. Someone outside that
    // set must get neither an initial view nor an opportunity to dispatch.
    {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        assert!(!trace.signers.contains(&98));
        let mut outsider = socket::authenticate(*bundle::ADDRESS.get().unwrap(), 7, 98).await;
        assert!(matches!(
            tokio::time::timeout(socket::LIMIT, outsider.next())
                .await
                .unwrap(),
            Some(Ok(Message::Close(_)))
        ));
    }
    let views = |app: &Harness| {
        (0..trace.signers.len())
            .map(|i| snapshot(app, i))
            .collect::<Vec<_>>()
    };

    if let Some(home) = &home {
        let i = app.open_home(trace.signers[0], home).await;
        app.fire(i, on("cf-input", "cf-input", json!({"value":"Ada"})))
            .await;
        app.change_home(i, 0, gesture::click("Save name")).await;
    }
    println!("{}", json!({"views":views(&app)}));
    for step in trace.steps {
        if step.event == "profile" {
            let i = app
                .open_home(trace.signers[step.actor], home.as_ref().unwrap())
                .await;
            app.fire(i, on("cf-input", "cf-input", json!({"value":step.text})))
                .await;
            app.change_home(i, step.actor, gesture::click("Save name"))
                .await;
            println!("{}", json!({"views":views(&app)}));
            continue;
        }
        if step.event == "reload" {
            app.reload(step.actor).await;
            println!("{}", json!({"views":views(&app)}));
            continue;
        }
        let mut g = on(&step.tag, &step.event, step.detail.unwrap_or(Value::Null));
        if let Some(text) = step.text.as_deref() {
            g = g.text(text);
        }
        if let Some(n) = step.index {
            g = g.nth(n);
        }
        let submission = app.submit(step.actor, g);
        // LIFE-41. Submit the real listener's arguments as a different test
        // principal before committing the authorized gesture.
        if let Some(other) = step.refuse_as {
            use commonfabric_core_server::protocol::ClientMessage;
            use futures_util::SinkExt;
            use tokio_tungstenite::tungstenite::Message;
            let (mut peer, _) = socket::connect_view(
                *bundle::ADDRESS.get().unwrap(),
                7,
                hash,
                trace.signers[other],
                false,
                root,
            )
            .await;
            let event = submission.event.clone().expect("Expected a durable event");
            let id = event.client_event_id.clone();
            peer.send(Message::Binary(
                ClientMessage::Event(event).encode().unwrap().into(),
            ))
            .await
            .unwrap();
            let result = socket::outcome(&mut peer, &id).await;
            assert!(
                matches!(result, Outcome::Refused { .. }),
                "Expected refusal, got {result:?}"
            );
        }
        let delivery = app.settle(submission).await;
        let outcome = match delivery.outcome {
            Some(Outcome::Committed { .. }) => "committed",
            Some(Outcome::Refused { .. }) => "refused",
            None if delivery.submission.predicted.refused => "blocked",
            None => "local",
            other => panic!("Unexpected settlement: {other:?}"),
        };
        println!("{}", json!({"outcome":outcome,"views":views(&app)}));
    }
    app.shutdown().await;
}
