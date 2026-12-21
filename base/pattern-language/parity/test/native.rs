//! Runs a trace against the server's mounted-listener harness. The installer
//! resolves named bootstrap rows against the native compiler's fresh lock.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../../../runtime/core/server/tests/support/bundle.rs"]
mod bundle;
#[allow(dead_code)]
#[path = "../../../../runtime/core/tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "../../../../runtime/core/server/tests/support/gesture.rs"]
mod gesture;
#[allow(dead_code)]
#[path = "../../../../runtime/core/server/tests/support/installed.rs"]
mod installed;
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

    pub(super) fn policy(
        plan: &ExecutablePlan,
    ) -> commonfabric_core_server::directory::CreationPolicy {
        serde_json::from_value(
            serde_json::json!({"reviewed_actions": reviews::reviewed_actions(plan)}),
        )
        .unwrap()
    }

    pub(super) fn seed(
        dir: &std::path::Path,
        compiled: &super::CompiledPlan,
        signers: &[u8],
        mut config: Json,
    ) -> HostResult<PathBuf> {
        let source = dir.join("instance.plan");
        std::fs::write(&source, &compiled.plan_bytes)?;
        let root = decode_executable(&compiled.plan_bytes)?;
        let mut required = std::collections::BTreeSet::new();
        let mut libraries = vec![source.clone()];
        let discover = |plan: &ExecutablePlan| {
            plan.sub_plans
                .values()
                .filter_map(|sub| match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash.0),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        required.extend(discover(&root));
        for link in compiled.links.iter().rev() {
            let plan = decode_executable(&link.plan_bytes)?;
            if plan.header.lineage == root.header.lineage && !required.contains(&link.plan_hash) {
                continue;
            }
            required.extend(discover(&plan));
            let path = dir.join(format!("{}.plan", super::socket::hex(&link.plan_hash)));
            std::fs::write(&path, &link.plan_bytes)?;
            libraries.push(path);
        }
        let mut ordered = vec![];
        let seeds = config["rows"].as_array_mut().unwrap();
        for row in &mut *seeds {
            if row["singleton"] != false {
                continue;
            }
            ordered.push(row.take());
        }
        seeds.retain(|r| !r.is_null());
        super::installed::create(dir, 7, &super::socket::key(signers[0]), &root);
        let db = super::installed::path(dir, 7);
        if ordered.iter().any(|row| row["provider"].is_string()) {
            use commonfabric_core_store::instances::{InterfaceCell, InterfaceRow, Labeled};
            use commonfabric_core_store::schema::key::Kind;
            let mut store = Store::open(&db)?;
            store.prepare_instances()?;
            let (&interface, contract) = root.interface.requires.first_key_value().unwrap();
            let title = contract
                .outputs
                .iter()
                .find(|(_, col)| col.name.current.index_key() == b"title")
                .unwrap()
                .0
                .0;
            let identity = store.space_identity()?;
            let owner = store.configured_instance(root.header.lineage)?;
            for (ordinal, row) in ordered.iter_mut().enumerate() {
                let Some(hash) = row["provider"].as_str() else {
                    continue;
                };
                let provider =
                    decode_executable(&std::fs::read(dir.join(format!("{hash}.plan")))?)?;
                assert!(provider.interface.provides.contains_key(&interface));
                let key = RelationKey {
                    lineage: root.header.lineage,
                    relation: RelationId(row["relation"].as_u64().unwrap().try_into()?),
                };
                let occurrence = fixture_row_id(&identity, owner, key, Some(ordinal as u64));
                let entry = InterfaceRow {
                    instance: *store
                        .configured_instance(provider.header.lineage)?
                        .as_bytes(),
                    plan: executable_hash(&provider)?.0,
                    existence: 0,
                    allow_skip: false,
                    fields: [(
                        title,
                        InterfaceCell::Value(Labeled {
                            label: 0,
                            value: Value::text(&Text::from(row["title"].as_str().unwrap())),
                        }),
                    )]
                    .into(),
                };
                for field in row["fields"].as_object_mut().unwrap().values_mut() {
                    if field["ref"].is_string() {
                        *field = serde_json::json!({"instance":entry.instance});
                    }
                }
                store.write(|w| {
                    w.put_interface(
                        Id::from_bytes([8; 32]),
                        occurrence,
                        &entry,
                        &[(FieldId(title), Kind::Text)].into(),
                        &[],
                    )
                })?;
            }
        }
        super::installed::seed(
            dir,
            7,
            &decode_executable(&compiled.plan_bytes)?,
            PlanAssets::load(&libraries)?,
            signers,
            serde_json::from_value(config)?,
        );
        if !ordered.is_empty() {
            install(
                &db,
                &source,
                &ordered,
                &super::socket::key(signers[0]).did().to_string(),
            )?;
        }
        Ok(db)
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
            .filter(|e| e.attributes.get("id").is_none_or(|id| id != "test-profile"))
            .map(|e| json!({"text":if tag == "cf-markdown" {e.attributes.get("content").unwrap_or(&e.text)} else {&e.text},"value":e.value,"pressed":e.attributes.get("aria-pressed")}))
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

/// Confirm the mounted action on its test session at the displayed positions.
async fn confirm(
    ws: &mut socket::Socket,
    signer: u8,
    event: &mut commonfabric_core_server::protocol::EventMessage,
    positions: commonfabric_core_server::protocol::Positions,
    target: Value,
) {
    use commonfabric_core_abi::space::{Nonce, Review, TemplateReview};
    use futures_util::{SinkExt, StreamExt};
    use socket::hex;
    use tokio_tungstenite::tungstenite::Message;
    let instance: [u8; 32] = event.instance.as_slice().try_into().unwrap();
    let owner = event
        .owning_row
        .as_deref()
        .unwrap_or(&instance)
        .try_into()
        .unwrap();
    let template = target["templateHash"].as_str().unwrap();
    let action = TemplateReview {
        owning_row: owner,
        template_hash: hex::decode(template).unwrap().try_into().unwrap(),
        action_node: target["node"].as_u64().unwrap() as u32,
        positions,
    };
    let request = Review {
        request_id: 5,
        space_id: event.space.as_slice().try_into().unwrap(),
        verb_id: event.handler,
    }
    .encode_template(instance, action)
    .unwrap();
    ws.send(Message::Binary(request.into())).await.unwrap();
    let response = tokio::time::timeout(socket::LIMIT, ws.next())
        .await
        .expect("Missing review nonce")
        .unwrap()
        .unwrap()
        .into_data();
    let response = Nonce::decode(&response).unwrap();
    assert_eq!(response.request_id, 5);
    let nonce = response.nonce;
    let mut positions_json = json!({"space":positions.space});
    if let Some(user) = positions.user {
        positions_json["user"] = json!(user);
    }
    use commonfabric_core_kernel::trusted::{SessionCrypto, Values};
    use commonfabric_core_server::plans::ReviewCrypto;
    let disclosed: Values = serde_json::from_value(target["disclosed"].clone()).unwrap();
    let digest = ReviewCrypto.disclosure_digest(&disclosed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let payload = json!({
        "plan_hash":hex(&event.plan.unwrap()),
        "template_hash":template,
        "action_node":action.action_node.to_string(),
        "instance":hex(&instance),
        "owning_row":hex(&owner),
        "positions":positions_json,
        "disclosed_digest":digest,
        "user_inputs":target["inputs"],
        "nonce":hex(&nonce),
        "gesture_time":now.as_millis() as u64
    })
    .to_string();
    let signature = socket::key(signer)
        .try_sign(&commonfabric_core_kernel::trusted::SignedGesture::to_be_signed(&payload))
        .unwrap()
        .to_vec();
    event.evidence = Some(
        commonfabric_core_kernel::trusted::SignedGesture {
            payload,
            key: socket::key(signer).public_key().to_vec(),
            signature,
        }
        .encode_evidence(),
    );
}

#[tokio::main(worker_threads = 2)]
async fn main() {
    let mut trace: Trace = serde_json::from_reader(std::io::stdin()).unwrap();
    let request = CompileRequest {
        entry: trace.entry,
        modules: trace.modules,
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let mut compiled = compile(&request);
    // Give each provider its own durable lineage while keeping the interface
    // IDs assigned by the consumer's lock.
    let mut pins = BTreeMap::new();
    let mut bindings = vec![];
    for (i, row) in trace.seeds.iter_mut().enumerate() {
        let Some(name) = row["provider"].as_str() else {
            continue;
        };
        let lock = &compiled.updated_lock;
        let relation = lock.relations.active[&format!("{name}/PerSpace")];
        for (field, id) in &lock.fields[&relation].active {
            for kind in ["input", "state"] {
                if let Some(key) = lock.exports.active.get(&format!("{kind}:{name}.{field}")) {
                    bindings.push(serde_json::json!([key, relation, id]));
                }
            }
        }
        let mut provider = compiled
            .links
            .iter()
            .find(|p| p.root == name)
            .unwrap()
            .clone();
        let mut plan = decode_executable(&provider.plan_bytes).unwrap();
        plan.header.lineage = LineageId([i as u8 + 10; 32]);
        provider.plan_hash = executable_hash(&plan).unwrap().0;
        provider.plan_bytes = encode_executable(&plan).unwrap();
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
    config["inputs"].as_array_mut().unwrap().extend(bindings);
    let dir = tempfile::tempdir().unwrap();
    let db = rows::seed(dir.path(), &compiled, &trace.signers, config).unwrap();
    let hash = PlanHash(compiled.plan_hash);
    let root = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let policy = rows::policy(&decode_executable(&compiled.plan_bytes).unwrap());
    let mut app = Harness::start_with_policy(dir, compiled, &trace.signers, Some(policy)).await;
    // Authentication opens a directory socket. A nonmember must still
    // be denied the installed space and its initial view.
    {
        assert!(!trace.signers.contains(&98));
        let (_outsider, token) = socket::open_engine(format!("ws://{}/ws", app.addr), 98).await;
        let (status, _) = socket::get_with_bearer(
            app.addr,
            &format!("{}/api/bootstrap", installed::prefix(7)),
            Some(&socket::hex(&token)),
        )
        .await;
        assert!(
            matches!(status, 403 | 404),
            "Unexpected outsider status {status}"
        );
    }
    let views = |app: &Harness| {
        (0..trace.signers.len())
            .map(|i| snapshot(app, i))
            .collect::<Vec<_>>()
    };

    println!("{}", json!({"views":views(&app)}));
    for step in trace.steps {
        if step.event == "profile" {
            let delivery = app
                .fire(
                    step.actor,
                    on(&step.tag, "cf-submit", json!({"value":step.text})).nth(0),
                )
                .await;
            assert!(matches!(delivery.outcome, Some(Outcome::Committed { .. })));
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
        let mut submission = app.submit(step.actor, g);
        if let Some(event) = submission.event.as_mut()
            && let Some((target, positions, ws)) = app.review(step.actor)
        {
            confirm(ws, trace.signers[step.actor], event, positions, target).await;
        }
        // A reviewed event carries session-bound evidence. Its rejection here
        // checks replay protection. The plain trace checks the handler itself.
        if let Some(other) = step.refuse_as {
            use commonfabric_core_server::protocol::ClientMessage;
            use futures_util::SinkExt;
            use tokio_tungstenite::tungstenite::Message;
            let (mut peer, _) =
                socket::connect_view(app.addr, 7, hash, trace.signers[other], false, root).await;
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

    let _dir = app.stop().await;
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
