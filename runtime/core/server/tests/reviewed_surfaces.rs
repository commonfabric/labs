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
use commonfabric_core_kernel::trusted::SignedGesture;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::CreationPolicy,
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_proof,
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
  saved: TrustedActionWrite<Default<string, "">, typeof save,"Save","Room">;
};
const save = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.saved = detail.value;
});
export default pattern((s: PatternState<State>) => ({
  save: save(s), saved: s.saved,
  [UI]: <div>{s.title}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.title]} oncf-submit={save(s)} />{s.saved}</div>
}));
"#;

async fn install(
    owner: &mut Socket,
    target: Space,
    bundle: SourceBundle,
    expected_hash: [u8; 32],
    root: bool,
) -> [u8; 32] {
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Check,
        bundle,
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
    assert_eq!(plan_hash, expected_hash);
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(root)),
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
    id.as_slice().try_into().unwrap()
}

fn signed_gesture(payload: &serde_json::Value, signer: u8) -> SignedGesture {
    let payload = payload.to_string();
    let signature = key(signer)
        .try_sign(&commonfabric_core_kernel::trusted::SignedGesture::to_be_signed(&payload))
        .unwrap()
        .to_vec();
    SignedGesture {
        payload,
        key: key(signer).public_key().to_vec(),
        signature,
    }
}

fn sign(payload: &serde_json::Value, signer: u8) -> Vec<u8> {
    signed_gesture(payload, signer).encode_evidence()
}

struct MountedAction {
    view: u32,
    review: Review,
    binding: TemplateReview,
    hash: [u8; 32],
    verb: u32,
    saved: u32,
    lock: PlanLock,
}

async fn mount(
    dir: &Path,
    root: bool,
    policy: impl FnOnce(serde_json::Value) -> serde_json::Value,
) -> (Server, Socket, Socket, MountedAction) {
    mount_source(dir, root, policy, SOURCE).await
}

async fn mount_source(
    dir: &Path,
    root: bool,
    policy: impl FnOnce(serde_json::Value) -> serde_json::Value,
    source: &str,
) -> (Server, Socket, Socket, MountedAction) {
    let entry = "main.tsx".to_owned();
    let modules = std::collections::BTreeMap::from([(entry.clone(), source.to_owned())]);
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&CompileRequest {
        entry: entry.clone(),
        modules: modules.clone(),
        lock: None,
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    else {
        panic!("Expected an executable")
    };
    let hash = compiled.plan_hash;
    // Pin the lineage before startup so the saved plan has the configured hash.
    let bundle = SourceBundle {
        entry,
        modules,
        lock: Some(compiled.updated_lock.to_json().unwrap().into_bytes()),
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let (&verb, export) = plan.interface.verbs.first_key_value().unwrap();
    let template = plan.templates.values().next().unwrap();
    let template_hash = template_hash(template).unwrap();
    let mut settings = policy(json!({
        "plan": hex::encode(hash), "kind": "template", "verb": export.handler.0,
        "template": hex::encode(template_hash), "action": "0",
        "purpose": "save", "inputs": {"0": "detail"}
    }));
    settings["creators"] = json!({did(&id(1)): 2});
    fs::write(dir.join("creation.json"), settings.to_string()).unwrap();
    let server = Server::start(dir, 99).await;
    let (mut owner, target) = if root {
        let mut owner = server.connect(1).await;
        let mut space = genesis(10, 1, 7);
        space.genesis.root = Some(plan.header.lineage);
        space.genesis.sign(&key(10)).unwrap();
        let target = (id(10), create(&mut owner, &space).await);
        (owner, target)
    } else {
        setup(&server).await
    };
    let instance = install(&mut owner, target, bundle, hash, root).await;
    commit(
        &mut owner,
        target,
        12,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let browser = socket::authenticate(server.addr, 10, 1).await;
    let (browser, first) = socket::subscription(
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
        template_hash,
        action_node: 0,
        positions: first.positions,
    };
    let saved = plan
        .interface
        .outputs
        .iter()
        .find(|(_, v)| v.name.current.index_key() == b"saved")
        .unwrap()
        .0;
    (
        server,
        owner,
        browser,
        MountedAction {
            view: template.view.0,
            review,
            binding,
            hash,
            verb: verb.0,
            saved: saved.0,
            lock: compiled.updated_lock,
        },
    )
}

fn endorse_plan(surface: serde_json::Value) -> serde_json::Value {
    json!({"require_plan_endorsement":true, "endorsed_plans": [surface["plan"]]})
}

impl MountedAction {
    async fn resume(&self, addr: SocketAddr) -> (Socket, ServerMessage) {
        let mut reconnect = socket::authenticate(addr, 10, 1).await;
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 42,
            space: self.review.space_id.to_vec(),
            instance: self.binding.owning_row.to_vec(),
            view: self.view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: Some(self.binding.positions),
            include_changes: true,
            session_values: vec![],
        });
        let bytes = exchange(&mut reconnect, request.encode().unwrap()).await;
        (reconnect, ServerMessage::decode(&bytes).unwrap())
    }

    async fn request(&self, browser: &mut Socket, binding: TemplateReview) -> Vec<u8> {
        exchange(
            browser,
            self.review
                .encode_template(self.binding.owning_row, binding)
                .unwrap(),
        )
        .await
    }

    async fn payload(&self, browser: &mut Socket) -> serde_json::Value {
        let nonce = Nonce::decode(&self.request(browser, self.binding).await).unwrap();
        // The wire carries the end of the directory's one-minute review window.
        let issued_at = nonce.expires_at_ms - 60_000;
        let mut positions = json!({"space":self.binding.positions.space});
        if let Some(user) = self.binding.positions.user {
            positions["user"] = json!(user);
        }
        let instance = hex::encode(self.binding.owning_row);
        json!({
            "plan_hash":hex::encode(self.hash), "template_hash":hex::encode(self.binding.template_hash), "action_node":"0",
            "instance":instance,"owning_row":instance,
            "positions":positions,"disclosed_digest":hex::encode(content_hash(br#"[["0","Room"]]"#)),
            "user_inputs":{"detail":"committed"},"nonce":hex::encode(nonce.nonce),"gesture_time":now().max(issued_at)
        })
    }

    fn message(&self, n: u8, evidence: Option<Vec<u8>>) -> EventMessage {
        let detail = Value::Record([(0, Value::text(&"committed".into()))].into());
        EventMessage {
            space: self.review.space_id.to_vec(),
            instance: self.binding.owning_row.to_vec(),
            handler: self.review.verb_id,
            client_event_id: vec![n; 32],
            plan: Some(self.hash),
            created_at_ms: now() as f64,
            arguments: arguments(&[(0, detail)].into()).unwrap(),
            evidence,
            session_values: vec![0; 4],
            owning_row: None,
            dependencies: vec![],
        }
    }

    /// The session values of a page that chose the row which `event` created,
    /// before it knows the identifier of that row.
    fn chosen(&self, dir: &Path, event: &EventMessage) -> Vec<u8> {
        use commonfabric_core_store::{log, schema::projection::Place};
        let shards = dir.join("spaces/data");
        let file = commonfabric_core_server::directory::sharded_path(&shards, self.review.space_id)
            .join("space.sqlite");
        let query = "SELECT outcome FROM events WHERE retry_key = ?";
        let database = rusqlite::Connection::open(file).unwrap();
        let outcome = database.query_row(query, [&event.client_event_id], |row| row.get(0));
        let outcome: Vec<u8> = outcome.unwrap();
        let log::EventOutcome::Invocation { receipt, .. } =
            log::EventOutcome::decode(&outcome).unwrap()
        else {
            panic!("{event:?}")
        };
        let commonfabric_core_store::schema::outcome::Disposition::Committed { minted, .. } =
            receipt.disposition
        else {
            panic!("{receipt:?}")
        };
        let [line] = minted.as_slice() else {
            panic!("{minted:?}")
        };

        // Finds the table that has a field and the number of the field.
        let table = |scope: &str, name: &str| {
            let relations = self.lock.relations.active.iter();
            let mut found = relations.filter_map(|(key, relation)| {
                let field = self.lock.fields.get(relation)?.active.get(name)?;
                key.ends_with(scope).then_some((*relation, *field))
            });
            let (Some(found), None) = (found.next(), found.next()) else {
                panic!("{name}: {:?}", self.lock.relations.active)
            };
            found
        };
        let (session, chosen) = table("/PerSession", "chosen");
        let (lines, _) = table("", "text");
        let partition = u32::from_le_bytes(id(1)[..4].try_into().unwrap()).max(1);
        let relation = commonfabric_core_ir::plan::RelationId(session);
        let instance = self.binding.owning_row;
        let row = commonfabric_core_exec::client::session_key(instance, relation, partition);
        let number = Place::join(line.place, line.ordinal);
        [
            &1u32.to_le_bytes()[..],
            &[10],
            &session.to_le_bytes(),
            row.id.as_bytes(),
            &chosen.to_le_bytes(),
            &[20],
            &lines.to_le_bytes(),
            &(event.client_event_id.len() as u32).to_le_bytes(),
            &event.client_event_id,
            &line.site,
            &number.to_le_bytes(),
        ]
        .concat()
    }

    async fn assert_refused(&self, browser: &mut Socket) {
        let reply = self.request(browser, self.binding).await;
        assert!(matches!(
            ServerMessage::decode(&reply).unwrap(),
            ServerMessage::Refusal(_)
        ));
        refused(&invoke(browser, self.message(4, None)).await);
    }

    async fn assert_commit(&self, browser: &mut Socket, server: &Server) {
        let proof = sign(&self.payload(browser).await, 1);
        assert!(proof.len() < 6_000);
        let committed = invoke(browser, self.message(10, Some(proof.clone()))).await;
        assert!(
            matches!(committed.outcomes[0].kind, Outcome::Committed { .. }),
            "{committed:?}"
        );
        refused(&invoke(browser, self.message(11, Some(proof))).await);
        self.assert_saved(server, "committed").await;
    }

    async fn assert_saved(&self, server: &Server, expected: &str) {
        let mut reader = server.connect(2).await;
        let current = subscribe(
            &mut reader,
            (self.review.space_id, self.binding.owning_row),
            self.saved,
        )
        .await;
        let encoded = arguments(&[(1, Value::text(&expected.into()))].into()).unwrap();
        assert!(
            current
                .rows
                .windows(encoded.len() - 8)
                .any(|v| v == &encoded[8..])
        );
    }
}

fn refused(frame: &FrameMessage) {
    assert!(
        matches!(&frame.outcomes[0].kind,Outcome::Refused{reason} if reason.class()==ReasonClass::Evidence),
        "{frame:?}"
    );
}

#[tokio::test]
async fn t_client_12_self_declared_actions_still_require_a_fresh_signed_gesture() {
    for settings in [
        json!({}),
        json!({"require_plan_endorsement":false,"endorsed_plans":[hex::encode([7; 32])]}),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (server, _owner, mut browser, action) = mount(dir.path(), false, |_| settings).await;
        refused(&invoke(&mut browser, action.message(4, None)).await);
        action.assert_commit(&mut browser, &server).await;
        server.stop().await;
    }
}

#[tokio::test]
async fn a_mounted_control_can_satisfy_a_named_field_contract() {
    let source = SOURCE
        .replace("TrustedActionWrite", "TrustedActionUiContract")
        .replace("typeof save,", "");
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, action) =
        mount_source(dir.path(), false, endorse_plan, &source).await;
    refused(&invoke(&mut browser, action.message(4, None)).await);
    action.assert_commit(&mut browser, &server).await;
    server.stop().await;
}

/// The creation registers the label class of the new instance's policy in the
/// commit that consumes the signed gesture.
#[tokio::test]
async fn a_reviewed_action_can_create_an_instance_with_a_policy() {
    let source = SOURCE
        .replace(
            "import { pattern,",
            "import { type Confidential, type InstanceRef, pattern,",
        )
        .replace(
            "type State = {",
            r#"type Reader = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "READER" }];
type AlbumState = {
  title: string;
  pages: Default<{ text: string }[], []>;
  note: Confidential<Default<string, "">, Reader>;
};
export const Album = pattern((s: PatternState<AlbumState>) => ({ title: s.title, [UI]: <p>{s.note}</p> }));
type Shown = InstanceRef<{ title: string }>;
type State = {
  albums: Default<{ album: Shown }[], []>;"#,
        )
        .replace(
            "  s.saved = detail.value;",
            r#"  const album: Shown = Album({ title: "New", pages: [{ text: "one" }] });
  s.albums.push({ album });
  s.saved = detail.value;"#,
        )
        .replace("READER", &did(&id(9)));
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, action) =
        mount_source(dir.path(), false, endorse_plan, &source).await;
    action.assert_commit(&mut browser, &server).await;
    server.stop().await;
}

/// CLIENT-46. The signature belongs to the event as the page sent it, which
/// names the row of the earlier event by its cause.
#[tokio::test]
async fn a_reviewed_action_can_use_the_row_of_an_earlier_event() {
    let source = SOURCE
        .replace("import { pattern,", "import { type PerSession, pattern,")
        .replace(
            "type State = {",
            r#"type Line = { text: string };
type State = {
  lines: Default<Line[], []>;
  chosen?: PerSession<Line>;"#,
        )
        .replace(
            "  s.saved = detail.value;",
            r#"  s.saved = `${detail.value} ${s.chosen?.text ?? "nothing"}`;"#,
        )
        .replace(
            "export default",
            r#"const add = handler<void, State>((_, s) => { s.lines.push({ text: "mine" }); });
export default"#,
        )
        .replace("save: save(s),", "save: save(s), add: add(s),");
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, mut action) =
        mount_source(dir.path(), false, endorse_plan, &source).await;
    let mut add = action.message(9, None);
    add.handler = action.lock.handlers.active["entry#add"];
    add.arguments = arguments(&Default::default()).unwrap();
    let added = invoke(&mut browser, add.clone()).await;
    assert!(
        matches!(added.outcomes[0].kind, Outcome::Committed { .. }),
        "{added:?}"
    );
    if let Some(delta) = added.deltas.first() {
        action.binding.positions = delta.positions;
    }

    let proof = sign(&action.payload(&mut browser).await, 1);
    let mut save = action.message(10, Some(proof));
    save.dependencies = vec![add.client_event_id.clone()];
    save.session_values = action.chosen(dir.path(), &add);
    // The page sends the event again when an answer is lost.
    for _ in 0..2 {
        let frame = invoke(&mut browser, save.clone()).await;
        let answer = frame.outcomes.first().or(frame.replies.first());
        let committed = match &answer.expect("an answer").kind {
            Outcome::Committed { .. } => true,
            Outcome::Receipt(o) => matches!(o.disposition, Disposition::Committed { .. }),
            _ => false,
        };
        assert!(committed, "{frame:?}");
    }
    action.assert_saved(&server, "committed mine").await;
    server.stop().await;
}

#[tokio::test]
async fn a_review_of_a_signed_draft_survives_restart() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type RequiresIntegrity,
  type TrustedActionUiContract, UI,
} from "@commonfabric/pattern-language";
type Field = Default<string, "">;
type State = {
  title: Default<string, "Room">;
  draft: TrustedActionUiContract<Field, "Save", "Room">;
  reviewed: TrustedActionUiContract<
    RequiresIntegrity<Field, ["Room"]>, "Review", "Reviewer"
  >;
};
const save = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.draft = detail.value;
});
const review = handler<{}, State>((_, s) => {
  s.reviewed = s.draft;
});
export default pattern((s: PatternState<State>) => ({
  save: save(s),
  saved: s.reviewed,
  [UI]: <div>
    {s.title}
    <cf-input data-ui-pattern="Room" data-ui-event-integrity="Room"
      data-ui-action="Save" discloses={[s.title]} oncf-submit={save(s)} />
    {s.draft}
    <cf-button data-ui-pattern="Reviewer" data-ui-event-integrity="Reviewer"
      data-ui-action="Review" discloses={[s.draft]} onClick={review(s)}>
      Review
    </cf-button>
  </div>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let (server, owner, mut browser, mut action) =
        mount_source(dir.path(), false, endorse_plan, source).await;
    let proof = sign(&action.payload(&mut browser).await, 1);
    let draft = invoke(&mut browser, action.message(10, Some(proof))).await;
    assert!(
        matches!(draft.outcomes[0].kind, Outcome::Committed { .. }),
        "{draft:?}"
    );

    action.review.verb_id = action.lock.handlers.active["entry#review"];
    action.binding.action_node = 1;
    action.binding.positions = draft.deltas[0].positions;
    let mut message = action.message(11, None);
    message.arguments = arguments(&Default::default()).unwrap();
    refused(&invoke(&mut browser, message.clone()).await);
    let mut payload = action.payload(&mut browser).await;
    payload["action_node"] = json!("1");
    payload["user_inputs"] = json!({});
    payload["disclosed_digest"] = json!(hex::encode(content_hash(br#"[["1","committed"]]"#)));
    message.client_event_id = vec![12; 32];
    message.evidence = Some(sign(&payload, 1));
    let review = invoke(&mut browser, message).await;
    assert!(
        matches!(review.outcomes[0].kind, Outcome::Committed { .. }),
        "{review:?}"
    );
    drop((browser, owner));
    server.stop().await;

    let server = Server::start(dir.path(), 99).await;
    action.assert_saved(&server, "committed").await;
    server.stop().await;
}

#[tokio::test]
async fn t_client_12_strict_mode_refuses_unlisted_plans() {
    for settings in [
        json!({"require_plan_endorsement":true}),
        json!({"require_plan_endorsement":true,"endorsed_plans":[hex::encode([7; 32])]}),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (server, _owner, mut browser, action) = mount(dir.path(), false, |_| settings).await;
        action.assert_refused(&mut browser).await;
        server.stop().await;
    }
}

#[tokio::test]
async fn explicit_binding_endorses_only_its_configured_inputs_even_on_an_endorsed_plan() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, action) = mount(
        dir.path(),
        false,
        |surface| json!({"require_plan_endorsement":true,"reviewed_actions":[surface]}),
    )
    .await;
    action.assert_commit(&mut browser, &server).await;
    server.stop().await;

    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (server, _owner, mut browser, action) = mount(dir.path(), false, |mut surface| {
            surface["inputs"]["0"] = json!("different");
            json!({
                "require_plan_endorsement":strict,
                "endorsed_plans":[surface["plan"]],
                "reviewed_actions":[surface]
            })
        })
        .await;
        action.assert_refused(&mut browser).await;
        server.stop().await;
    }
}

#[tokio::test]
async fn reviewed_submission_uses_the_draft_after_resuming_at_the_current_position() {
    use commonfabric_core_exec::{Datum, Value as Input, client::session_key};
    use commonfabric_core_ir::plan::{FieldId, PlanHash, RelationId};

    let dir = tempfile::tempdir().unwrap();
    // A remote view makes the draft a server-side input to REFRESH.
    let source = SOURCE
        .replace("type Default,", "type Default, type PerSession, type Wish,")
        .replace(
            "type State = {",
            r#"type State = { alias?: Wish<string,"home","alias">; draft: PerSession<Default<string, "">>;"#,
        )
        .replace(
            "s.saved = detail.value;",
            "s.saved = detail.value + s.draft;",
        )
        .replace("{s.saved}</div>", r#"{s.saved}{s.draft}{s.alias??"Guest"}</div>"#);
    let (server, _owner, browser, action) =
        mount_source(dir.path(), true, endorse_plan, &source).await;
    let mut event = socket::browser_event(&browser, 10, PlanHash(action.hash), &[10; 32]);
    drop(browser);
    let (mut reconnect, reply) = action.resume(server.addr).await;
    let ServerMessage::First(first) = reply else {
        panic!("Expected a checked session baseline, got {reply:?}");
    };
    assert_eq!(first.positions, action.binding.positions);
    assert!(!first.dictionaries.identifiers.is_empty());

    let (&relation, fields) = action
        .lock
        .fields
        .iter()
        .find(|(_, fields)| fields.active.contains_key("draft"))
        .unwrap();
    let partition = u32::from_le_bytes(id(1)[..4].try_into().unwrap()).max(1);
    event.session_values.insert(
        (
            session_key(action.binding.owning_row, RelationId(relation), partition),
            FieldId(fields.active["draft"]),
        ),
        Datum::new(
            Input::Text(" draft".into()),
            commonfabric_core_kernel::LabelDictionary::new().public(),
        ),
    );
    let bytes = commonfabric_core_abi::Core::encode_event(&event).unwrap();
    let ClientMessage::Event(draft) = ClientMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    let proof = sign(&action.payload(&mut reconnect).await, 1);
    let mut message = action.message(10, Some(proof));
    message.session_values = draft.session_values.clone();
    let frame = invoke(&mut reconnect, message).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    // The next draft uses the browser queue again. It must be able to
    // allocate an ingress ID immediately after the directory's commit.
    let mut refresh = action.message(11, None);
    refresh.handler = commonfabric_core_exec::client::views::REFRESH.0;
    refresh.arguments.clear();
    refresh.session_values = draft.session_values;
    let next = invoke(&mut reconnect, refresh).await;
    assert!(
        matches!(next.outcomes[0].kind, Outcome::Committed { .. }),
        "{next:?}"
    );
    action.assert_saved(&server, "committed draft").await;
    server.stop().await;
}

#[tokio::test]
async fn reconnect_after_review_receives_the_committed_value() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, action) = mount(dir.path(), false, endorse_plan).await;
    let proof = sign(&action.payload(&mut browser).await, 1);
    let frame = invoke(&mut browser, action.message(10, Some(proof))).await;
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    let prior = action.binding.positions;
    let (_, reply) = action.resume(server.addr).await;
    let (positions, rows) = match reply {
        ServerMessage::First(first) => (first.positions, first.rows),
        ServerMessage::Frame(mut frame) => {
            let change = frame.deltas.remove(0);
            (change.positions, change.delta)
        }
        other => panic!("{other:?}"),
    };
    assert!(
        positions.space > prior.space,
        "{positions:?} after {prior:?}"
    );
    let encoded = arguments(&[(1, Value::text(&"committed".into()))].into()).unwrap();
    assert!(rows.windows(encoded.len() - 8).any(|v| v == &encoded[8..]));
    server.stop().await;
}

#[tokio::test]
async fn first_reviewed_write_reuses_the_browser_writer_reservation() {
    // The work recorder fixes its path for the lifetime of the process.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("work.jsonl");
    if std::env::var_os("CF_REVIEW_WORK_CHILD").is_none() {
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .env("CF_REVIEW_WORK_CHILD", "1")
                .env("CF_WORK_LOG", &log)
                .args([
                    "--exact",
                    "first_reviewed_write_reuses_the_browser_writer_reservation"
                ])
                .status()
                .unwrap()
                .success()
        );
        let events = fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|r| r["request"] == "event")
            .collect::<Vec<_>>();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0]["writer"]["transactions"], 1, "{events:?}");
        assert_eq!(events[0]["writer"]["syncs"], 1, "{events:?}");
        return;
    }
    let (server, _owner, mut browser, action) = mount(dir.path(), true, endorse_plan).await;
    let proof = sign(&action.payload(&mut browser).await, 1);
    fs::write(std::env::var_os("CF_WORK_LOG").unwrap(), []).unwrap();
    let committed = invoke(&mut browser, action.message(10, Some(proof))).await;
    assert!(matches!(
        committed.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    server.stop().await;
}

#[tokio::test]
async fn designated_root_commits_a_reviewed_write_from_its_mounted_template() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, action) = mount(dir.path(), true, endorse_plan).await;
    refused(&invoke(&mut browser, action.message(4, None)).await);
    action.assert_commit(&mut browser, &server).await;
    server.stop().await;
}

#[tokio::test]
async fn a_review_nonce_is_single_use_across_binary_and_json_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _owner, mut browser, action) = mount(dir.path(), false, endorse_plan).await;
    let mut payload = action.payload(&mut browser).await;
    let mut gesture = signed_gesture(&payload, 1);
    let binary = gesture.encode_evidence();
    assert!(binary.len() < 6_000);
    let json = serde_json::to_vec(&json!({
        "payload": gesture.payload, "key": gesture.key, "signature": gesture.signature,
    }))
    .unwrap();
    assert!(json.len() > 18_000);

    // The key ends the frame and the signature precedes it.
    let mut tampered = binary.clone();
    *tampered.last_mut().unwrap() ^= 1;
    refused(&invoke(&mut browser, action.message(14, Some(tampered))).await);
    let mut tampered = binary.clone();
    let end = tampered.len() - gesture.key.len() - 1;
    tampered[end] ^= 1;
    refused(&invoke(&mut browser, action.message(19, Some(tampered))).await);
    gesture.payload.push(' ');
    refused(
        &invoke(
            &mut browser,
            action.message(15, Some(gesture.encode_evidence())),
        )
        .await,
    );
    payload["nonce"] = json!(hex::encode([0; 32]));
    refused(&invoke(&mut browser, action.message(16, Some(sign(&payload, 1)))).await);

    let committed = invoke(&mut browser, action.message(17, Some(json))).await;
    assert!(matches!(
        committed.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    refused(&invoke(&mut browser, action.message(18, Some(binary))).await);
    action.assert_commit(&mut browser, &server).await;
    server.stop().await;
}

#[tokio::test]
async fn newly_saved_template_requires_one_matching_signed_gesture_per_write() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, mut browser, action) = mount(dir.path(), false, endorse_plan).await;
    let binding = action.binding;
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
        let reply = action.request(&mut browser, invalid).await;
        assert!(matches!(
            ServerMessage::decode(&reply).unwrap(),
            ServerMessage::Refusal(_)
        ));
    }
    let payload = action.payload(&mut browser).await;
    let mut tool = action.message(3, None);
    tool.handler = action.verb;
    tool.plan = None;
    tool.session_values.clear();
    refused(&invoke(&mut owner, tool).await);
    refused(&invoke(&mut browser, action.message(4, None)).await);
    refused(&invoke(&mut browser, action.message(5, Some(sign(&payload, 2)))).await);
    for (n, field, value) in [
        (6, "template_hash", hex::encode([8; 32])),
        (7, "action_node", "1".to_owned()),
        (8, "disclosed_digest", hex::encode(content_hash(b"[]"))),
        (9, "plan_hash", hex::encode([7; 32])),
        (14, "owning_row", hex::encode([9; 32])),
    ] {
        let mut wrong = payload.clone();
        wrong[field] = json!(value);
        refused(&invoke(&mut browser, action.message(n, Some(sign(&wrong, 1)))).await);
    }
    let mut other_owner = action.message(15, Some(sign(&payload, 1)));
    other_owner.owning_row = Some(vec![9; 32]);
    // An undelivered outer row is refused before checking its signed payload.
    let reply = invoke(&mut browser, other_owner).await;
    assert!(
        matches!(&reply.outcomes[0].kind, Outcome::Refused {reason}
        if reason.class() == ReasonClass::NotFound),
        "{reply:?}"
    );
    let mut wrong_input = payload.clone();
    wrong_input["user_inputs"]["detail"] = json!("other");
    refused(
        &invoke(
            &mut browser,
            action.message(13, Some(sign(&wrong_input, 1))),
        )
        .await,
    );
    action.assert_commit(&mut browser, &server).await;
    server.stop().await;
}

#[tokio::test]
async fn confidential_owner_review_is_bound_to_the_signers_partition() {
    use commonfabric_core_exec::{cfc::ReviewTarget, client::session_key};
    let source = r#"
import {pattern, handler, type Default, type PatternState, type PerUser, type TrustedActionUiContract, UI, type Confidential, type CurrentPrincipal, type RequiresOwner} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}]>;
type State = {
  request: PerUser<TrustedActionUiContract<Private<{title: string} | undefined>, "RenameEvent", "CalendarEdit">>;
  receipts: PerUser<Private<Default<{title: string}[], []>>>;
};
const rename = handler<RequiresOwner<void>, State>((_, s) => {
  s.request = {title:"renamed"};
  s.receipts.push({title:"accepted"});
});
export default pattern((s: PatternState<State>) => ({
  rename: rename(s), request: s.request, receipts: s.receipts,
  [UI]: <button data-ui-pattern="CalendarEdit" data-ui-event-integrity="CalendarEdit" data-ui-action="RenameEvent" onClick={rename(s)}>Rename</button>
}));
"#;
    let entry = "main.tsx".to_owned();
    let modules = std::collections::BTreeMap::from([(entry.clone(), source.to_owned())]);
    let response = compile_in_process(&CompileRequest {
        entry: entry.clone(),
        modules: modules.clone(),
        lock: None,
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{}", serde_json::to_string(&response).unwrap())
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let (&verb, export) = plan.interface.verbs.first_key_value().unwrap();
    let (relation, contract) = plan
        .relations
        .iter()
        .find_map(|(&id, relation)| {
            relation.fields.values().find_map(|field| {
                Some((
                    id,
                    plan.policies[&field.write_ceiling?]
                        .condition(commonfabric_core_ir::plan::atom_kind::UI_ACTION)?
                        .ui_contract()?,
                ))
            })
        })
        .unwrap();
    let template = ReviewTarget::template_hash(export.handler, &contract);
    let hash = compiled.plan_hash;
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"),json!({"creators":{did(&id(1)):2},"reviewed_actions":[{
      "plan":hex::encode(hash),"verb":verb.0,"template":template,"action":"RenameEvent","purpose":"calendar edit","inputs":{}
    }]}).to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let instance = install(
        &mut owner,
        target,
        SourceBundle {
            entry,
            modules,
            lock: Some(compiled.updated_lock.to_json().unwrap().into_bytes()),
        },
        hash,
        false,
    )
    .await;
    let review = Review {
        space_id: target.0,
        request_id: 5,
        verb_id: verb.0,
    }
    .encode_pattern(instance)
    .unwrap();
    let nonce = Nonce::decode(&exchange(&mut owner, review).await).unwrap();
    let row = |n| {
        session_key(
            instance,
            relation,
            u32::from_le_bytes(id(n)[..4].try_into().unwrap()).max(1),
        )
    };
    for (n, signer, partition) in [(2, 1, 1), (3, 2, 1), (4, 1, 2), (5, 1, 1), (6, 1, 1)] {
        let payload = json!({"plan_hash":hex::encode(hash),"template_hash":template,"action_node":"RenameEvent",
        "instance":hex::encode(instance),"owning_row":hex::encode(row(partition).id.as_bytes()),
        "positions":{"space":if n==2 {2} else {1}},"disclosed_digest":hex::encode(content_hash(b"[]")),"user_inputs":{},"nonce":hex::encode(nonce.nonce),"gesture_time":now()});
        let mut m = event(
            (target.0, instance),
            n,
            SpaceVerbId::Leave,
            vec![0; 4],
            Some(sign(&payload, signer)),
        );
        m.handler = verb.0;
        m.plan = Some(hash);
        let reply = invoke(&mut owner, m).await;
        if n == 5 {
            assert!(
                matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
                "{reply:?}"
            );
        } else {
            refused(&reply);
        }
    }
    drop(owner);
    server.stop().await;

    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let view = |field: &str| {
        *compiled
            .updated_lock
            .views
            .active
            .iter()
            .find(|(name, _)| name.ends_with(field))
            .unwrap()
            .1
    };
    let app = (target.0, instance);
    let request = subscribe(&mut owner, app, view(".request")).await;
    let encoded = arguments(&[(1, Value::text(&"renamed".into()))].into()).unwrap();
    assert!(
        request
            .rows
            .windows(encoded.len() - 8)
            .any(|v| v == &encoded[8..])
    );
    let receipts = subscribe(&mut owner, app, view(".receipts")).await;
    let changes = commonfabric_core_abi::decode_projection(&receipts.rows, false).unwrap();
    assert!(changes.values().flatten().any(|edit| matches!(edit,
        commonfabric_core_exec::client::views::Edit::Update { fields, .. }
        if fields.values().flatten().any(|field| matches!(&field.value,
            Some(commonfabric_core_store::schema::Value::Array(entries)) if matches!(entries.as_slice(),[Some(commonfabric_core_store::schema::Value::Ref(_))]))))));
    server.stop().await;
}
