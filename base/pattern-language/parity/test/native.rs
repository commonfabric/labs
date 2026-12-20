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
    refusal: Option<String>,
}

#[allow(dead_code)]
mod rows {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/rows.rs"));

    pub(super) fn seed(root: &std::path::Path, config: &mut Json) -> HostResult<()> {
        let source = root.join(format!(
            "{}.plan",
            config["spaces"][0]["plan_hash"].as_str().unwrap()
        ));
        let db: PathBuf = serde_json::from_value(config["bootstrap"]["database"].take())?;
        config["bootstrap"]
            .as_object_mut()
            .unwrap()
            .remove("database");
        config["spaces"][0]["sqlite_path"] = serde_json::json!(db);
        let mut seeds = config["bootstrap"]["rows"].take();
        let mut ordered = vec![];
        let mut args = vec![];
        let mut libraries = vec![];
        for row in seeds.as_array_mut().unwrap() {
            if row["singleton"] != false {
                continue;
            }
            if let Some(hash) = row["provider"].as_str() {
                args.extend([
                    format!("{hash}.plan"),
                    row["title"].as_str().unwrap().to_owned(),
                    row["relation"].to_string(),
                    ordered.len().to_string(),
                ]);
                libraries.push(hash.to_owned());
            }
            ordered.push(row.take());
        }
        seeds.as_array_mut().unwrap().retain(|r| !r.is_null());
        config["bootstrap"]["rows"] = seeds;
        config["spaces"][0]["libraries"] = serde_json::json!(libraries);
        if !ordered.is_empty() {
            install(
                &db,
                &source,
                &ordered,
                &super::socket::key(1).did().to_string(),
            )?;
        }
        if !args.is_empty() {
            let dir = db.parent().unwrap();
            std::fs::copy(&source, dir.join("instance.plan"))?;
            for arg in args.chunks_exact(4) {
                std::fs::copy(root.join(&arg[0]), dir.join(&arg[0]))?;
            }
            let status =
                std::process::Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/members"))
                    .current_dir(dir)
                    .args(args)
                    .stdout(std::process::Stdio::null())
                    .status()?;
            assert!(status.success());
        }
        Ok(())
    }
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
        rows::seed(root, &mut config).unwrap();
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
            members.insert(id, json!({"collection":vec![8;32],"order":order.0}));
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
        "code",
        "small",
        "aside",
        "blockquote",
        "cf-badge",
        "h4",
    ] {
        let values: Vec<_> = view
            .all(tag)
            .map(|e| json!({"text":e.text,"value":e.value,"pressed":e.attributes.get("aria-pressed")}))
            .collect();
        result.insert(tag, values);
    }
    json!(result)
}

fn compile(request: &CompileRequest) -> CompiledPlan {
    match compile_in_process(request) {
        CompileResponse::Analyzed {
            executable: Some(p),
            ..
        } => *p,
        other => panic!("Rewrite compilation failed: {other:?}"),
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() {
    let mut trace: Trace = serde_json::from_reader(std::io::stdin()).unwrap();
    let mut request = CompileRequest {
        entry: trace.entry,
        modules: trace.modules,
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let mut compiled = compile(&request);
    // A bound provider needs its own durable lineage with the consumer's
    // interface IDs. Compile the authored exports under that reserved lock.
    let mut bindings = vec![];
    let mut pins = BTreeMap::new();
    for (i, row) in trace.seeds.iter_mut().enumerate() {
        let Some(name) = row["provider"].as_str() else {
            continue;
        };
        let mut lock = compiled.updated_lock.clone();
        lock.lineage = socket::hex(&[u8::try_from(i + 1).unwrap(); 32]);
        let relation = lock.relations.active[&format!("{name}/PerSpace")];
        bindings.extend(
            bundle::singleton_inputs(&lock)
                .into_iter()
                .filter(|b| b[1] == relation),
        );
        request.lock = Some(lock);
        request.lock_mode = LockMode::Check;
        let provider = compile(&request)
            .links
            .into_iter()
            .find(|link| link.root == name)
            .unwrap();
        let plan = decode_executable(&provider.plan_bytes).unwrap();
        pins.insert(
            name.to_owned(),
            (
                commonfabric_core_store::schema::RelationKey {
                    lineage: plan.header.lineage,
                    relation: RelationId(relation),
                },
                compiled.updated_lock.fields[&relation].active["pinned"],
            ),
        );
        row["title"] = row["fields"]["title"].clone();
        row["provider"] = json!(socket::hex(&provider.plan_hash));
        compiled.links.push(provider);
    }
    let mut config = bootstrap(&compiled, trace.seeds);
    config["inputs"]
        .as_array_mut()
        .unwrap()
        .extend(bindings.into_iter().map(|b| json!(b)));
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("space.db");
    config["database"] = json!(db);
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
            let event = submission.event.clone().unwrap_or_else(|| {
                panic!(
                    "Expected a durable event for {} {:?}, refused={}",
                    step.event, step.text, submission.predicted.refused
                )
            });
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
        let rejected = matches!(delivery.outcome, Some(Outcome::Refused { .. }))
            || (delivery.outcome.is_none() && delivery.submission.predicted.refused);
        assert_eq!(
            rejected,
            step.refusal.is_some(),
            "Unexpected outcome for {} {:?}: {:?}",
            step.event,
            step.text,
            delivery.outcome
        );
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
    // SendMember must commit the provider's state as well as the counter
    // in the chat. Read the provider lineage after the server parks it.
    if !pins.is_empty() {
        use commonfabric_core_store::{binding::Store, schema::Value as Stored};
        let store = Store::open(db).unwrap();
        let mut reader = store.reader().unwrap();
        let mut pinned = BTreeMap::new();
        for (name, (key, field)) in pins {
            let rows = reader.read(|s| s.scan_relation(key)).unwrap();
            let [row] = rows.as_slice() else {
                panic!("Expected one {name} state row, got {rows:?}")
            };
            let Stored::Bool(value) = row.fields[&field] else {
                panic!("Expected a pin flag")
            };
            pinned.insert(name, value);
        }
        println!("{}", json!(pinned));
    }
}
