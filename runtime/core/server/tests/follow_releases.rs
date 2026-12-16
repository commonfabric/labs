//! A directory reopened under a stricter prediction rule must still admit
//! an owner save or a signed release without exposing the rejected root.
#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "support/release_cli.rs"]
mod release_cli;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{
    PlanHash, Prediction, TemplateNode, decode_executable, executable_hash,
};
use commonfabric_core_server::protocol::*;
use commonfabric_core_store::{
    binding::{Row, SourcePlan, Store},
    events::PrincipalId,
    schema::RelationKey,
    space::AdminChange,
};
use commonfabric_core_verify::{PlanRejection, PlanSchema, verify_plan};
use futures_util::SinkExt;
use release_cli::{Server, database, did, setup};
use std::{fs, path::Path};
use tokio_tungstenite::tungstenite::Message;

const ROOT: &str = r#"
import {handler, pattern, type PatternState, type Confidential, type CurrentPrincipal, type Default, UI} from '@commonfabric/pattern-language';
type State = {title: Confidential<Default<string,"empty">, readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;}]>};
const update = handler<{},State>((_,s) => {s.title = "Ada";});
export const Profile = pattern((s: PatternState<State>) => ({
    update: update(s), title: s.title,
    [UI]: <button onClick={update(s)}>Update</button>
}));
"#;
const CONSUMER: &str = r#"
import {pattern, type PatternState, type Wish} from '@commonfabric/pattern-language';
type State = {title?: Wish<string,"home","title">};
export const Page = pattern((s: PatternState<State>) => ({message: s.title ?? "Unavailable"}));
"#;

struct Retained {
    instance: [u8; 32],
    hash: PlanHash,
    view: u32,
    verb: u32,
    relation: RelationKey,
    rows: Vec<Row>,
}

// Install through the storage boundary while the process is stopped.
// The live listener never accepts an executable from the fixture.
fn retain_rejected(path: &Path) -> Retained {
    let mut db = Store::open(path).unwrap();
    let (root, bytes, batch) = db
        .read(|s| {
            let root = s.root_instance()?.unwrap();
            Ok((
                root,
                s.plan_bytes(root.plan)?.unwrap(),
                s.image_positions()?.batch,
            ))
        })
        .unwrap();
    let files = db.source_bundle(root.plan).unwrap().unwrap().files.unwrap();
    let mut plan = decode_executable(&bytes).unwrap();
    verify_plan(&plan).unwrap();
    let TemplateNode::Element { events, .. } =
        &mut plan.templates.values_mut().next().unwrap().root
    else {
        panic!()
    };
    events.values_mut().next().unwrap().prediction = Prediction::SessionLocal;
    assert_eq!(
        verify_plan(&plan).unwrap_err(),
        PlanRejection::EventPrediction
    );
    let hash = executable_hash(&plan).unwrap();
    assert_eq!(
        PlanSchema::stored(&plan, root.plan).unwrap_err(),
        PlanRejection::HashMismatch
    );
    let source = files.record("fixture").unwrap();
    db.install_plans_with_source(
        &[SourcePlan {
            plan: &plan,
            entry: &files.entry,
            export: "Profile",
            debug: None,
        }],
        &source,
        Some(&files),
    )
    .unwrap();
    let owner = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
    db.write(|w| {
        w.install_root_candidate(commonfabric_core_store::instances::Instance {
            plan: hash,
            ..root
        })?;
        w.record_admin(
            batch,
            owner,
            AdminChange::Install {
                lineage: root.lineage.0,
                plan: hash.0,
                bundle: Some(source.bundle_hash),
            },
        )
    })
    .unwrap();
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&files.lock).unwrap())
            .unwrap();
    let relation = RelationKey {
        lineage: root.lineage,
        relation: *plan.relations.keys().next().unwrap(),
    };
    let rows = db.read(|s| s.scan_relation(relation)).unwrap();
    assert!(!rows.is_empty());
    db.park().unwrap();
    Retained {
        instance: *root.id.as_bytes(),
        hash,
        view: lock.views.active["entry#Profile.title"],
        verb: plan.interface.verbs.keys().next().unwrap().0,
        relation,
        rows,
    }
}

async fn assert_closed(s: &Server<'_>, old: &Retained) {
    let mut socket = socket::authenticate_url(format!("{}/ws", s.origin), 1).await;
    let space = SigningKey::from_seed(&[1; 32]).did().digest().to_vec();
    for once in [true, false] {
        let request = SubscribeMessage {
            sub_id: 3,
            request_id: 1,
            space: space.clone(),
            instance: old.instance.to_vec(),
            view: old.view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        };
        let bytes = request
            .encode_read(&ReadOptions {
                once,
                ..Default::default()
            })
            .unwrap();
        socket.send(Message::Binary(bytes.into())).await.unwrap();
        let reply = socket::receive(&mut socket).await;
        assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    }
    let event = ClientMessage::Event(EventMessage {
        space,
        instance: old.instance.to_vec(),
        handler: old.verb,
        client_event_id: vec![17; 32],
        plan: Some(old.hash.0),
        created_at_ms: commonfabric_core_client::now() as f64,
        arguments: vec![0; 4],
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
    });
    socket
        .send(Message::Binary(event.encode().unwrap().into()))
        .await
        .unwrap();
    let reply = socket::receive(&mut socket).await;
    assert!(
        matches!(&reply, ServerMessage::Frame(f) if f.replies.iter().chain(&f.outcomes).any(|o| matches!(o.kind,Outcome::Rejected {..}))),
        "{reply:?}"
    );
}

async fn recover(auto: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    fs::write(root.join("main.tsx"), ROOT).unwrap();
    fs::write(root.join("consumer.tsx"), CONSUMER).unwrap();
    let s = Server::start(root, &cli);
    let home = s.call(1, &["home", "setup", "main.tsx", "--lock", "profile.lock"]);
    let base = home["address"].as_str().unwrap();
    let lineage = home["lineage"].as_str().unwrap();
    assert_eq!(
        s.call(1, &["follows", base])["edits"],
        serde_json::json!([])
    );
    s.call(1, &["call", &format!("{base}/~root/update"), "{}"]);
    let db = database(root, base);
    let app = s.call(1, &["create"]);
    let address = app["address"].as_str().unwrap();
    let installed = s.call(1, &["save", address, "consumer.tsx", "--first"]);
    let consumer = s.call(
        1,
        &[
            "instantiate",
            address,
            installed["lineage"].as_str().unwrap(),
        ],
    );
    let message = format!("{}/message", consumer["instance"].as_str().unwrap());
    assert!(s.call(1, &["read", &message]).to_string().contains("Ada"));
    drop(s);
    let old = retain_rejected(&db);
    let s = Server::start(root, &cli);
    let base = s.address(base);
    let message = s.address(&message);
    assert_closed(&s, &old).await;
    assert!(
        s.call(1, &["lineages", &base])
            .to_string()
            .contains(&hex::encode(old.hash.0))
    );
    let wish = s.call(1, &["read", &message]);
    assert!(wish["edits"].to_string().contains("Unavailable"), "{wish}");
    assert!(!wish.to_string().contains("Ada"));
    fs::write(
        root.join("main.tsx"),
        ROOT.replace("Update</button>", "Save</button>"),
    )
    .unwrap();
    let saved = if auto {
        let publication = s.call(1, &["create"]);
        let source = publication["address"].as_str().unwrap();
        let saved = s.call(
            1,
            &[
                "save",
                source,
                "main.tsx",
                "--first",
                "--lock",
                "profile.lock",
            ],
        );
        s.call(
            1,
            &[
                "publish",
                source,
                lineage,
                "--audience",
                "everyone",
                "--offer-source",
            ],
        );
        s.call(
            1,
            &[
                "follow",
                &base,
                lineage,
                "--source",
                source,
                "--publisher",
                &did(1),
                "--mode",
                "auto",
                "--hold-ms",
                "0",
                "--keep-source",
            ],
        );
        s.call(1, &["wake-followers", source, lineage]);
        let follows = s.call(1, &["follows", &base]);
        assert!(follows.to_string().contains("current"), "{follows}");
        saved
    } else {
        s.call(1, &["save", &base, "main.tsx", "--lock", "profile.lock"])
    };
    assert_eq!(
        s.call(1, &["resolve", &format!("{base}/~root")])["target"]["plan_hash"],
        saved["plan_hash"]
    );
    assert!(
        s.call(1, &["read", &format!("{base}/~root/title")])
            .to_string()
            .contains("Ada")
    );
    assert!(s.call(1, &["read", &message]).to_string().contains("Ada"));
    drop(s);
    let db = Store::open(db).unwrap();
    assert_eq!(
        db.read(|s| s.scan_relation(old.relation)).unwrap(),
        old.rows
    );
}

#[tokio::test]
async fn owner_save_repairs_rejected_home() {
    recover(false).await;
}

#[tokio::test]
async fn automatic_release_repairs_rejected_home() {
    recover(true).await;
}
