//! Signed template gestures on a pattern saved through the directory protocol.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    administration::{Condition, Options},
    session::{ClientKind, Control, Open},
    source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    space::{TemplateReview, arguments},
};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, PlanLock, compile_in_process};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::plan::{decode_executable, template_hash};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::CreationPolicy,
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_bytes,
    },
    protocol::*,
};
use serde_json::json;

use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

include!("support/directory.rs");
use call::Value;

const SOURCE: &str = r#"
import { pattern, handler, UI, type PatternState, type Default, type TrustedActionWrite } from "@commonfabric/pattern-language";
type State = {
  title: Default<string, "Room">;
  saved: TrustedActionWrite<Default<string, "">, typeof save>;
};
const save = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.saved = detail.value;
});
export default pattern((s: PatternState<State>) => ({
  save: save(s), saved: s.saved,
  [UI]: <div>{s.title}<cf-input discloses={[s.title]} oncf-submit={save(s)} />{s.saved}</div>
}));
"#;

async fn install(
    owner: &mut Socket,
    target: Space,
) -> ([u8; 32], commonfabric_core_ir::plan::ExecutablePlan) {
    let entry = "main.tsx".to_owned();
    let modules = std::collections::BTreeMap::from([(entry.clone(), SOURCE.to_owned())]);
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Init,
        bundle: SourceBundle {
            entry: entry.clone(),
            modules: modules.clone(),
            lock: None,
        },
    };
    let options = Options {
        condition: Some(Condition::First),
        client_event_id: Some(vec![1; 32]),
        ..Default::default()
    };
    let reply = exchange(owner, save.encode_with(&options).unwrap()).await;
    let (response, _) = SourceMessage::decode_with(&reply).unwrap();
    let SourceMessage::SavePatternResult {
        result: SaveResult::Accepted {
            lock, plan_hash, ..
        },
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(
        owner,
        event(target, 2, SpaceVerbId::Instantiate, args, None),
    )
    .await;
    let Outcome::Receipt(o) = &created.replies[0].kind else {
        panic!("{created:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(Value::Bytes(id)),
        ..
    } = &o.disposition
    else {
        panic!("{o:?}")
    };
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = compile_in_process(&CompileRequest {
        entry,
        modules,
        lock: Some(lock),
        lock_mode: commonfabric_core_compiler::LockMode::Check,
        edits: Default::default(),
        limits: Default::default(),
    })
    else {
        panic!("Expected the installed executable")
    };
    assert_eq!(plan.plan_hash, plan_hash);
    (
        id.as_slice().try_into().unwrap(),
        decode_executable(&plan.plan_bytes).unwrap(),
    )
}

fn sign(payload: &serde_json::Value, signer: u8) -> Vec<u8> {
    let payload = payload.to_string();
    let signature = key(signer)
        .try_sign(format!("cf-gesture\n{payload}").as_bytes())
        .unwrap()
        .to_vec();
    serde_json::to_vec(&json!({"signature":signature,"payload":payload})).unwrap()
}

#[tokio::test]
async fn newly_saved_template_requires_one_matching_signed_gesture_per_write() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, plan) = install(&mut owner, target).await;
    let hash = commonfabric_core_ir::plan::executable_hash(&plan)
        .unwrap()
        .0;
    let (&verb, export) = plan.interface.verbs.first_key_value().unwrap();
    let template = plan.templates.values().next().unwrap();
    commit(
        &mut owner,
        target,
        12,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let browser = socket::authenticate(server.addr, 10, 1).await;
    let (mut browser, first) = socket::subscription(
        browser,
        target.0.to_vec(),
        instance.to_vec(),
        true,
        template.view.0,
    )
    .await;
    let review = Review {
        space_id: target.0,
        request_id: 5,
        verb_id: export.handler.0,
    };
    let binding = TemplateReview {
        owning_row: instance,
        template_hash: template_hash(template).unwrap(),
        action_node: 0,
        positions: first.positions,
    };
    for invalid in [
        TemplateReview {
            template_hash: [8; 32],
            ..binding
        },
        TemplateReview {
            action_node: 1,
            ..binding
        },
        TemplateReview {
            owning_row: [9; 32],
            ..binding
        },
    ] {
        let reply = exchange(
            &mut browser,
            review.encode_template(instance, invalid).unwrap(),
        )
        .await;
        assert!(matches!(
            ServerMessage::decode(&reply).unwrap(),
            ServerMessage::Refusal(_)
        ));
    }
    let reply = exchange(
        &mut browser,
        review.encode_template(instance, binding).unwrap(),
    )
    .await;
    let nonce = Nonce::decode(&reply).unwrap();
    let mut positions = json!({"space":first.positions.space});
    if let Some(user) = first.positions.user {
        positions["user"] = json!(user);
    }
    let payload = json!({
        "plan_hash":hex::encode(hash), "template_hash":hex::encode(binding.template_hash), "action_node":"0",
        "instance":hex::encode(instance),"owning_row":hex::encode(instance),
        "positions":positions,"disclosed_digest":hex::encode(content_hash(br#"[["0","Room"]]"#)),
        "user_inputs":{"detail":"committed"},"nonce":hex::encode(nonce.nonce),"gesture_time":now()
    });
    let detail = Value::Record([(0, Value::text(&"committed".into()))].into());
    let args = arguments(&[(0, detail)].into()).unwrap();
    let message = |n, evidence| EventMessage {
        space: target.0.to_vec(),
        instance: instance.to_vec(),
        handler: export.handler.0,
        client_event_id: vec![n; 32],
        plan: Some(hash),
        created_at_ms: now() as f64,
        arguments: args.clone(),
        evidence,
        session_values: vec![0; 4],
        owning_row: None,
        dependencies: vec![],
    };
    let mut tool = message(3, None);
    tool.handler = verb.0;
    tool.plan = None;
    tool.session_values.clear();
    let refused = |frame: &FrameMessage| {
        assert!(
            matches!(&frame.outcomes[0].kind,Outcome::Refused{reason} if reason.class()==ReasonClass::Evidence),
            "{frame:?}"
        );
    };
    refused(&invoke(&mut owner, tool).await);
    refused(&invoke(&mut browser, message(4, None)).await);
    refused(&invoke(&mut browser, message(5, Some(sign(&payload, 2)))).await);
    for (n, field, value) in [
        (6, "template_hash", hex::encode([8; 32])),
        (7, "action_node", "1".to_owned()),
        (8, "disclosed_digest", hex::encode(content_hash(b"[]"))),
        (9, "plan_hash", hex::encode([7; 32])),
    ] {
        let mut wrong = payload.clone();
        wrong[field] = json!(value);
        refused(&invoke(&mut browser, message(n, Some(sign(&wrong, 1)))).await);
    }
    let mut wrong_input = payload.clone();
    wrong_input["user_inputs"]["detail"] = json!("other");
    refused(&invoke(&mut browser, message(13, Some(sign(&wrong_input, 1)))).await);
    let proof = sign(&payload, 1);
    let committed = invoke(&mut browser, message(10, Some(proof.clone()))).await;
    assert!(
        matches!(committed.outcomes[0].kind, Outcome::Committed { .. }),
        "{committed:?}"
    );
    refused(&invoke(&mut browser, message(11, Some(proof))).await);
    let mut reader = server.connect(2).await;
    let saved = plan
        .interface
        .outputs
        .iter()
        .find(|(_, v)| v.name.current.index_key() == b"saved")
        .unwrap()
        .0;
    let current = subscribe(&mut reader, (target.0, instance), saved.0).await;
    let encoded = arguments(&[(1, Value::text(&"committed".into()))].into()).unwrap();
    assert!(
        current
            .rows
            .windows(encoded.len() - 8)
            .any(|v| v == &encoded[8..])
    );
    server.stop().await;
}
