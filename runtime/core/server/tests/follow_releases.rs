//! Exercises Home upgrades across server restarts, including schema changes
//! and recovery from a root rejected by the current verifier.
#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "support/release_cli.rs"]
mod release_cli;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_compiler::{CompileResponse, LockMode, PlanLock, compile_in_process};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::plan::{
    PlanHash, Prediction, TemplateNode, decode_executable, executable_hash,
};
use commonfabric_core_server::directory::system::HOME_ROOT;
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
use serde_json::json;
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
                writer_changes: None,
                lineage: root.lineage.0,
                plan: hash.0,
                bundle: Some(source.bundle_hash),
            },
        )
    })
    .unwrap();
    let lock = PlanLock::parse(std::str::from_utf8(&files.lock).unwrap()).unwrap();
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
            session_values: vec![],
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

// The random addresses in the envelope can contain the same letters as
// the title. Check every value the scalar projection actually returned.
fn assert_title(read: serde_json::Value, expected: &str) {
    let fields: Vec<_> = read["edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|edit| edit["op"] == "update")
        .flat_map(|edit| edit["fields"].as_object().unwrap().values())
        .collect();
    assert_eq!(fields, [expected], "{read}");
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
    assert_title(s.call(1, &["read", &message]), "Ada");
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
    assert_title(s.call(1, &["read", &message]), "Unavailable");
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
        // Retaining the rejected plan installed the same source again.
        s.call(
            1,
            &[
                "save",
                &base,
                "main.tsx",
                "--lock",
                "profile.lock",
                "--revision",
                "2",
            ],
        )
    };
    assert_eq!(
        s.call(1, &["resolve", &format!("{base}/~root")])["target"]["plan_hash"],
        saved["plan_hash"]
    );
    assert_title(s.call(1, &["read", &format!("{base}/~root/title")]), "Ada");
    assert_title(s.call(1, &["read", &message]), "Ada");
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

/// The owner stops following, changes the pattern and saves the released
/// source again (LIFE-17). The plan is the release's. Its source is that of
/// the later save, which the next save and a branch both read.
#[test]
fn a_home_returns_to_released_source_after_a_local_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let file = root.join("main.tsx");
    fs::write(&file, ROOT).unwrap();
    let s = Server::start(root, &cli);
    let home = s.call(1, &["home", "setup", "main.tsx", "--lock", "profile.lock"]);
    let base = home["address"].as_str().unwrap();
    let lineage = home["lineage"].as_str().unwrap();
    let title = format!("{base}/~root/title");
    s.call(1, &["call", &format!("{base}/~root/update"), "{}"]);

    let released = ROOT.replace("Update</button>", "Save</button>");
    fs::write(&file, &released).unwrap();
    let publication = s.call(1, &["create"]);
    let source = publication["address"].as_str().unwrap();
    let lock = ["--lock", "profile.lock"];
    let release = s.call(
        1,
        &[&["save", source, "main.tsx", "--first"][..], &lock].concat(),
    );
    let publish = ["publish", source, lineage, "--audience", "everyone"];
    s.call(1, &[&publish[..], &["--offer-source"]].concat());
    let follow = ["follow", base, lineage, "--source", source, "--publisher"];
    let settings = ["--mode", "auto", "--hold-ms", "0", "--keep-source"];
    s.call(1, &[&follow[..], &[&did(1)], &settings].concat());
    s.call(1, &["wake-followers", source, lineage]);
    s.call(1, &["unfollow", base, lineage]);

    let save = |source: &str, revision: &str| {
        fs::write(&file, source).unwrap();
        let args = ["save", base, "main.tsx", "--update-lock", "--revision"];
        let reply = s.call(1, &[&args[..], &[revision], &lock].concat());
        fs::write(root.join("profile.lock"), reply["lock"].as_str().unwrap()).unwrap();
        reply
    };
    let changed = released
        .replace(
            "type State = {",
            r#"type State = {note: Default<string,"empty">, "#,
        )
        .replace("title: s.title,", "title: s.title, note: s.note,");
    assert_eq!(save(&changed, "2")["revision"], 3);
    let returned = save(&released, "3");
    assert_eq!(returned["plan_hash"], release["plan_hash"]);
    assert_ne!(returned["lock"], release["lock"]);
    let position = returned["receipt"]["position"].to_string();
    s.call(1, &["branch", base, &position]);
    assert_eq!(
        save(&format!("{released}// A comment.\n"), "4")["revision"],
        5
    );
    drop(s);
    let s = Server::start(root, &cli);
    assert_title(s.call(1, &["read", &s.address(&title)]), "Ada");
}

#[test]
fn home_lineage_is_pinned_to_the_original_pattern_names() {
    assert_eq!(
        HOME_ROOT.plan.header.lineage.0,
        content_hash(br#"["Home","InboxNotice","NoteCard","SpaceDetails","TaskCard"]"#)
    );
}

#[test]
fn startup_releases_reintroduced_home_fields_and_relations_once_and_upgrades_the_follower() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let s = Server::start(root, &cli);
    let home = s.call(1, &["home", "create", "--lock", "home.lock"]);
    let base = home["address"].as_str().unwrap();
    let lineage = home["lineage"].as_str().unwrap();
    let catalog = base.replace(&did(1), &did(9));

    // Retiring a draft field and a collection reserves their IDs. Startup
    // must allocate fresh IDs when the bundle declares them again.
    for (file, source) in &HOME_ROOT.request.modules {
        let earlier = source
            .replace("spaceLabel: Draft;", "")
            .replace("spaceLabel", "title")
            .replace(
                "directory: PerSpace<Private<Default<{ label: string }[], []>>>;",
                "",
            )
            .replace("state.directory", "state.spaces")
            .replace("home.label", "home.name");
        fs::write(root.join(file), earlier).unwrap();
    }
    // The deployment installed the bundled source in its catalog at startup.
    let earlier = s.call(
        9,
        &[
            "save",
            &catalog,
            "main.tsx",
            "--lock",
            "home.lock",
            "--update-lock",
            "--revision",
            "1",
        ],
    );
    s.call(9, &["publish", &catalog, lineage, "--offer-source"]);
    assert_eq!(
        s.call(1, &["wake-followers", &catalog, lineage])["woken"],
        1
    );
    assert_eq!(
        s.call(1, &["resolve", &format!("{base}/~root")])["target"]["plan_hash"],
        earlier["plan_hash"]
    );
    drop(s);

    let mut request = HOME_ROOT.request.clone();
    request.lock = Some(PlanLock::parse(earlier["lock"].as_str().unwrap()).unwrap());
    request.lock_mode = LockMode::Update;
    let CompileResponse::Analyzed {
        executable: Some(updated),
        ..
    } = compile_in_process(&request)
    else {
        panic!("Cannot extend the Home lock")
    };
    let fresh = &HOME_ROOT.compiled.updated_lock;
    let session = fresh.relations.active["entry#Home/PerSession"];
    assert_ne!(
        updated.updated_lock.fields[&session].active["spaceLabel"],
        fresh.fields[&session].active["spaceLabel"]
    );
    assert_ne!(
        updated.updated_lock.relations.active["entry#Home.directory"],
        fresh.relations.active["entry#Home.directory"]
    );
    assert_ne!(updated.plan_hash, HOME_ROOT.hash().0);
    let expected = hex::encode(updated.plan_hash);
    for _ in 0..2 {
        let s = Server::start(root, &cli);
        let catalog = s.address(&catalog);
        let publications = s.call(9, &["publications", &catalog]);
        let head = publications["edits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| &edit["fields"])
            .find(|row| row["1"] == lineage)
            .unwrap();
        assert_eq!(head["4"], hex::encode(3u64.to_le_bytes()));
        assert_eq!(head["5"], expected);
        assert_eq!(
            s.call(1, &["wake-followers", &catalog, lineage])["woken"],
            1
        );
        let resolved = s.call(1, &["resolve", &format!("{}/~root", s.address(base))]);
        assert_eq!(
            resolved["address"],
            s.address(home["instance"].as_str().unwrap())
        );
        assert_eq!(resolved["target"]["plan_hash"], expected);
        assert_eq!(
            s.call(1, &["read", &format!("{}/~root/spaces", s.address(base))])["status"],
            "first"
        );
    }
}

#[test]
fn merge_installs_the_rehearsed_release_with_its_apply_signature_and_survives_restore() {
    merge_release(false);
}

#[test]
fn merge_records_the_original_apply_delegation_after_reopen() {
    merge_release(true);
}

// Granting a second owner opens a streaming restore journal. Give the
// server a clean shutdown to checkpoint that grant before taking the
// backup and before restoring it. Drop alone simulates a crash.
fn stop_for_restore(server: Server<'_>) {
    #[cfg(unix)]
    {
        let mut server = server;
        assert!(
            std::process::Command::new("kill")
                .args(["-TERM", &server.child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        assert!(server.child.wait().unwrap().success());
    }
    #[cfg(not(unix))]
    drop(server);
}

fn merge_release(delegated: bool) {
    use commonfabric_core_identity::{Delegation, Kind, Scope};
    use commonfabric_core_server::directory::Directory;
    use commonfabric_core_store::{history::Branch, log::read_batch, signers, space::Provenance};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    fs::write(root.join("main.tsx"), ROOT).unwrap();
    let s = Server::start(root, &cli);
    let publisher = s.call(1, &["create"]);
    let source = publisher["address"].as_str().unwrap();
    let saved = s.call(1, &["save", source, "main.tsx", "--first"]);
    let lineage = saved["lineage"].as_str().unwrap();
    s.call(1, &["publish", source, lineage, "--audience", "everyone"]);
    let consumer = s.call(1, &["create"]);
    let space = consumer["address"].as_str().unwrap();
    let approver = if delegated { 3 } else { 1 };
    if delegated {
        s.call(
            1,
            &["grant", space, &did(approver), "owner", "--confirm-stdin"],
        );
    }
    let follow = s.call(
        1,
        &[
            "follow",
            space,
            lineage,
            "--source",
            source,
            "--publisher",
            &did(1),
            "--mode",
            "review",
            "--hold-ms",
            "0",
        ],
    );
    let branch = s.call(1, &["branch", space, &follow["position"].to_string()]);
    let id = branch["branch"].as_u64().unwrap();
    let owner = SigningKey::from_seed(&[1; 32]);
    let signer = if delegated { 2 } else { 1 };
    let key = SigningKey::from_seed(&[signer; 32]);
    let number = id.to_string();
    let mut args = vec!["apply", space, lineage, "1", "--branch", &number];
    let expected = delegated.then(|| {
        s.call(1, &["create", "--home"]);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let link = Delegation::issue(
            &owner,
            key.did().clone(),
            Some(SigningKey::from_seed(&[9; 32]).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            now,
            Some(now + 120_000),
        )
        .unwrap();
        fs::write(root.join("agent.link"), link.encode().unwrap()).unwrap();
        args.extend(["--delegation", "agent.link"]);
        Provenance {
            delegate: PrincipalId(key.did().digest()),
            delegation_ids: vec![link.id],
        }
    });
    s.call(signer, &args);
    stop_for_restore(s);
    let path = database(root, space);
    let original = {
        let store = Store::open(&path).unwrap();
        let branch = Branch::open(&store, PrincipalId(owner.did().digest()), id).unwrap();
        let [apply] = branch.events() else {
            panic!("Expected one rehearsal")
        };
        assert_eq!(apply.provenance, expected);
        assert!(apply.signature.as_ref().unwrap().signature().is_some());
        assert_eq!(
            store
                .read(|s| signers::by_id(s, apply.signer_id.unwrap()))
                .unwrap()
                .as_ref(),
            Some(key.public_key())
        );
        apply.clone()
    };
    let s = Server::start(root, &cli);
    let space = s.address(space);
    let backup = root.join("before-merge.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let source = s.address(source);
    s.wake(&source, lineage, &json!({"staged":1}));
    let fields = |server: &Server<'_>, space: &str| {
        let view = server.call(1, &["follows", space]);
        view["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == "update")
            .unwrap()["fields"]
            .clone()
    };
    assert_eq!(fields(&s, &space)["17"], "staged");
    let merge = s.call(approver, &["merge", &space, &id.to_string()]);
    let live = fields(&s, &space);
    assert_eq!(live["17"], "current", "{merge}");
    assert!(live["22"].is_null());
    assert_eq!(live["16"].as_array().unwrap().len(), 1);
    let plan = saved["plan_hash"].as_str().unwrap();
    assert!(
        s.call(1, &["lineages", &space]).to_string().contains(plan),
        "{merge}"
    );
    stop_for_restore(s);
    let store = Store::open(&path).unwrap();
    let space_id = store.space_genesis().unwrap().unwrap().space_id;
    let history = store.follow_history().unwrap();
    let ingress = store
        .read(|s| {
            let head = s.image_positions()?;
            let batch = read_batch(s, head.generation, head.batch - 1)?.unwrap();
            let [apply] = batch.events.as_slice() else {
                panic!("Expected a replayed release")
            };
            assert!(apply.outcome.applied());
            assert_eq!(apply.signer_id, original.signer_id);
            assert_eq!(apply.signature, original.signature);
            Ok(apply.ingress)
        })
        .unwrap();
    assert_eq!(store.event_provenance(ingress).unwrap(), expected);
    use commonfabric_core_exec::space_instance::following::release_links;
    let link = &release_links(&store).unwrap()[0];
    assert_eq!(link.owner_applied, Some(true));
    let (_, actor, _) = store
        .admin_changes(0)
        .unwrap()
        .into_iter()
        .find(|(batch, _, _)| *batch == link.batch)
        .unwrap();
    assert_eq!(
        actor.0,
        SigningKey::from_seed(&[approver; 32]).did().digest()
    );
    let admission = history.admissions().next().unwrap();
    assert_eq!(admission.record, link.record);
    assert_eq!(admission.actor, actor);
    assert!(admission.owner_applied);
    drop(store);
    Directory::restore_backup(&root.join("spaces"), space_id, &backup, false).unwrap();
    assert_eq!(
        Store::open(&path).unwrap().follow_history().unwrap(),
        history
    );
    let s = Server::start(root, &cli);
    let space = s.address(&space);
    s.wake(&s.address(&source), lineage, &json!({"current":1}));
    assert_eq!(fields(&s, &space)["16"], live["16"]);
    assert!(s.call(1, &["lineages", &space]).to_string().contains(plan));
    drop(s);
    let restored = Store::open(&path).unwrap();
    let restored_link = &release_links(&restored).unwrap()[0];
    assert_eq!(restored_link.owner_applied, Some(true));
    assert_eq!(restored_link.record, admission.record);
    let (_, restored_actor, _) = restored
        .admin_changes(0)
        .unwrap()
        .into_iter()
        .find(|(batch, _, _)| *batch == restored_link.batch)
        .unwrap();
    assert_eq!(restored_actor, actor);
}

/// A publishes, B follows in two spaces and C opens the apps. A release
/// carries a new pair, but only B can apply it in the review space.
#[test]
fn writer_changes_follow_the_installers_auto_or_review_decision() {
    use commonfabric_core_exec::space_instance::{SpaceInstance, following::release_links};
    use commonfabric_core_server::directory::Directory;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let creation = root.join("creation.json");
    let mut config: serde_json::Value =
        serde_json::from_slice(&fs::read(&creation).unwrap()).unwrap();
    config["creators"][did(2)] = 2.into();
    fs::write(creation, config.to_string()).unwrap();
    let code = r#"import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
        type Item = {title:string};
        type State = {items:TrustedActionWrite<Default<Item[],[]>,typeof append,"Append","Room">};
        const append = handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
        export const List = pattern((s:PatternState<State>)=>({
            [UI]:<cf-submit-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Append" onSubmit={append(s)}/>
        }));"#;
    let file = root.join("main.tsx");
    fs::write(&file, code).unwrap();
    let s = Server::start(root, &cli);
    let catalog = s.call(1, &["create"]);
    let source = catalog["address"].as_str().unwrap();
    let first = s.call(1, &["save", source, "main.tsx", "--first"]);
    let lineage = first["lineage"].as_str().unwrap();
    fs::write(root.join("lock"), first["lock"].as_str().unwrap()).unwrap();
    s.call(1, &["publish", source, lineage, "--audience", "everyone"]);
    let [auto, review] = ["auto", "review"].map(|mode| {
        let space = s.call(2, &["create"])["address"]
            .as_str()
            .unwrap()
            .to_owned();
        s.call(
            2,
            &[
                "follow",
                &space,
                lineage,
                "--source",
                source,
                "--publisher",
                &did(1),
                "--mode",
                mode,
                "--hold-ms",
                "0",
            ],
        );
        s.wake(
            source,
            lineage,
            &if mode == "review" {
                json!({"current":1,"staged":1})
            } else {
                json!({"current":1})
            },
        );
        if mode == "review" {
            s.call(2, &["apply", &space, lineage, "1"]);
        }
        let app = s.call(2, &["instantiate", &space, lineage])["instance"]
            .as_str()
            .unwrap()
            .to_owned();
        s.call(2, &["grant", &space, &did(3), "reader", "--confirm-stdin"]);
        (space, app)
    });
    stop_for_restore(s);
    for (space, _) in [&auto, &review] {
        let path = database(root, space);
        let backup = path.with_extension("before-second-release");
        rusqlite::Connection::open(path)
            .unwrap()
            .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
            .unwrap();
    }
    // Neither following space is resident when A publishes the successor.
    let s = Server::start(root, &cli);
    let source = s.address(source);
    fs::write(file, code.replace("Append", "Post")).unwrap();
    let next = s.call(
        1,
        &[
            "save",
            &source,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--revision",
            "1",
        ],
    );
    assert_ne!(first["plan_hash"], next["plan_hash"]);
    s.call(1, &["publish", &source, lineage, "--base", "1"]);
    let open = |app: &str| s.call(3, &["describe", &s.address(app)])["plan_hash"].clone();
    // Opening a space need not wait for the release. Drain the host work
    // before asserting which plan it installed (FOLLOW-18). The release can
    // replace the plan while the command describes it, which it then refuses.
    for app in [&auto.1, &review.1] {
        let describe = ["describe", &s.address(app)];
        s.command(3, &describe).output().unwrap();
    }
    s.wake(&source, lineage, &json!({"current":1,"staged":1}));
    assert_eq!(open(&auto.1), next["plan_hash"]);
    assert_eq!(open(&review.1), first["plan_hash"]);
    let reviewed = s.address(&review.0);
    let apply = ["apply", &reviewed, lineage, "2"];
    assert!(!s.command(3, &apply).output().unwrap().status.success());
    assert_eq!(open(&review.1), first["plan_hash"]);
    s.call(2, &apply);
    assert_eq!(open(&review.1), next["plan_hash"]);
    stop_for_restore(s);
    let issuer = PrincipalId(SigningKey::from_seed(&[2; 32]).did().digest());
    let author = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
    let saved_changes = {
        let core =
            SpaceInstance::open(Store::open(database(root, &source)).unwrap(), true).unwrap();
        let saved = core.installations(author).unwrap()[0].1;
        let approval = core.save_approval(author, saved).unwrap().unwrap();
        assert_eq!(approval.revision, 2);
        assert_eq!(hex::encode(approval.prior.unwrap()), first["plan_hash"]);
        approval.changes
    };
    for ((space, _), manual) in [(&auto, false), (&review, true)] {
        let core = SpaceInstance::open(Store::open(database(root, space)).unwrap(), true).unwrap();
        let updates = core.installations(issuer).unwrap();
        let [(prior, saved)] = updates.as_slice() else {
            panic!("{updates:?}")
        };
        assert_eq!(saved.actor, issuer);
        assert_eq!(saved.revision, 2);
        assert_eq!(hex::encode(prior.0), first["plan_hash"]);
        assert_eq!(hex::encode(saved.plan_hash.0), next["plan_hash"]);
        let read = |hash| {
            let bytes = core.executable_bytes(hash).unwrap().unwrap();
            commonfabric_core_ir::plan::decode_executable(&bytes).unwrap()
        };
        let changes = commonfabric_core_verify::upgrade::writer_changes(
            &read(*prior),
            &read(saved.plan_hash),
        );
        assert_eq!(changes.len(), 1);
        let links = release_links(core.store()).unwrap();
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|link| link.owner_applied == Some(manual)));
        assert_eq!(
            saved_changes,
            commonfabric_core_exec::upgrade::record_writer_changes(&changes)
        );
        let history = core.store().follow_history().unwrap();
        let admission = history
            .admissions()
            .find(|item| item.revision == 2)
            .unwrap();
        assert_eq!(admission.actor, issuer);
        assert_eq!(admission.owner_applied, manual);
        assert_eq!(admission.changes, saved_changes);
        assert!(
            links
                .iter()
                .any(|link| link.record == admission.record && link.batch == saved.position)
        );
        let id = core.space_id();
        drop(core);
        let backup = database(root, space).with_extension("before-second-release");
        Directory::restore_backup(&root.join("spaces"), id, &backup, false).unwrap();
    }
    let s = Server::start(root, &cli);
    for (space, _) in [&auto, &review] {
        s.call(2, &["lineages", &s.address(space)]);
    }
    s.call(1, &["wake-followers", &s.address(&source), lineage]);
    stop_for_restore(s);
    for ((space, _), manual) in [(auto, false), (review, true)] {
        let store = Store::open(database(root, &space)).unwrap();
        let history = store.follow_history().unwrap();
        let admission = history
            .admissions()
            .find(|item| item.revision == 2)
            .unwrap();
        assert_eq!(admission.changes, saved_changes);
        assert_eq!(admission.actor, issuer);
        let links = release_links(&store).unwrap();
        assert!(
            links
                .iter()
                .any(|link| link.record == admission.record && link.owner_applied == Some(manual))
        );
    }
}

// The store can contain a verified predecessor whose child identifies a
// gesture by handler alone. Its schema must survive current admission rules.
#[test]
fn save_repairs_an_import_with_a_handler_only_writer() {
    use commonfabric_core_compiler::CompileRequest;
    use commonfabric_core_ir::{
        identity::Id,
        plan::{SubPlanTarget, atom_kind},
    };
    use commonfabric_core_store::{
        binding::{SourceFiles, SourceInstall},
        events::{Admission, AdmissionConfig, EventTarget, IngressReservations, ReadAdmission},
        kept::{Element, SaveReceipt},
        schema::Value,
        sequencer::Sequencer,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), r#"import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
import {Child} from "./child";
export const Host = pattern((s:PatternState<{}>) => ({[UI]:<section><Child/></section>}));"#.into()),
            ("child.tsx".into(), r#"import {pattern,handler,UI,type PatternState,type TrustedActionWrite,type Default} from "@commonfabric/pattern-language";
type Note = {text:string};
type State = {title:Default<string,"Room">; notes:TrustedActionWrite<Default<Note[],[]>,typeof append,"Append","Room">};
const append = handler<{text:string},State>(({text},s)=>{s.notes.push({text});});
export const Child = pattern((s:PatternState<State>) => ({
    [UI]:<div>{s.title}<cf-submit-input discloses={[s.title]} data-ui-action="Append" data-ui-pattern="Room" data-ui-event-integrity="Room" onSubmit={append(s)} /></div>
}));"#.into()),
        ].into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    };
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&request)
    else {
        panic!("Cannot compile the paired successor")
    };
    let [link] = compiled.links.as_slice() else {
        panic!()
    };
    let mut child = decode_executable(&link.plan_bytes).unwrap();
    for writers in child
        .policies
        .values_mut()
        .filter_map(|p| p.authorized_writers.as_mut())
    {
        writers.clauses = writers
            .clauses
            .iter()
            .cloned()
            .map(|mut clause| {
                clause.alternatives = clause
                    .alternatives
                    .iter()
                    .cloned()
                    .map(|mut atom| {
                        if atom.kind == atom_kind::REVIEWED_HANDLER {
                            atom.parameters.truncate(1);
                        }
                        atom
                    })
                    .collect();
                clause
            })
            .collect();
    }
    assert_eq!(
        verify_plan(&child).unwrap_err(),
        PlanRejection::InvalidPolicy
    );
    let dependency = executable_hash(&child).unwrap();
    let mut host = decode_executable(&compiled.plan_bytes).unwrap();
    host.sub_plans.values_mut().next().unwrap().target = SubPlanTarget::Plan { hash: dependency };
    let hash = executable_hash(&host).unwrap();
    PlanSchema::stored_bundle(&host, hash, &[(dependency, child.clone())]).unwrap();

    let files = SourceFiles {
        entry: request.entry,
        modules: request
            .modules
            .into_iter()
            .map(|(name, code)| (name, code.into_bytes()))
            .collect(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    for (name, bytes) in &files.modules {
        fs::write(root.join(name), bytes).unwrap();
    }
    fs::write(root.join("room.lock"), &files.lock).unwrap();
    let source = files.record("fixture").unwrap();
    let s = Server::start(root, &cli);
    let created = s.call(1, &["create"]);
    let address = created["address"].as_str().unwrap();
    let path = database(root, address);
    drop(s);
    let mut db = Store::open(&path).unwrap();
    let owner = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
    let config = AdmissionConfig::default();
    let block = IngressReservations::open(&mut db, config.block_size, 0, |_| Ok(()))
        .unwrap()
        .take_block(&mut db)
        .unwrap();
    let target = EventTarget {
        instance: [4; 32],
        handler: 0,
        owning_row: None,
    };
    let Admission::New(event) = ReadAdmission::open(&db, config, block)
        .unwrap()
        .admit(owner, target, None, 100, 100)
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    let batch = db.read(|s| Ok(s.image_positions()?.batch + 1)).unwrap();
    let mut bytes = [
        owner.0,
        host.header.lineage.0,
        [53; 32],
        hash.0,
        source.bundle_hash,
    ]
    .concat();
    bytes.extend(event.ingress().to_le_bytes());
    let receipt = SaveReceipt::new(&Element {
        id: Id::from_bytes(content_hash(&batch.to_le_bytes())),
        position: batch,
        existence: 0,
        fields: [
            (1, Value::Bytes(bytes)),
            (2, Value::Bytes(files.lock.clone())),
            (3, Value::Bytes(dependency.0.to_vec())),
        ]
        .into(),
        field_labels: Default::default(),
        text: Default::default(),
    })
    .unwrap();
    let plans = [
        SourcePlan {
            plan: &child,
            entry: "child.tsx",
            export: "Child",
            debug: None,
        },
        SourcePlan {
            plan: &host,
            entry: "main.tsx",
            export: "Host",
            debug: None,
        },
    ];
    let prior =
        SourceInstall::with_receipt(event, 100, &plans, &source, &files, Some(receipt)).unwrap();
    Sequencer::open(&mut db, Default::default())
        .unwrap()
        .save_source(prior, None)
        .unwrap();
    db.park().unwrap();
    let s = Server::start(root, &cli);
    let space = s.address(address);
    let apply = |command| {
        s.call(
            1,
            &[
                command,
                &space,
                "main.tsx",
                "--lock",
                "room.lock",
                "--update-lock",
                "--revision",
                "1",
            ],
        )
    };
    apply("check");
    let installed = apply("save");
    assert_eq!(installed["revision"], 2);
    assert_eq!(installed["plan_hash"], hex::encode(compiled.plan_hash));

    // The next private version needs the exact child from its rehearsal.
    // Neither the branch base nor the new candidate carries that hash.
    let branch = s.call(1, &["branch", &space, &(batch + 1).to_string()])["branch"].to_string();
    let rehearse = |server: &Server<'_>, revision, suffix| {
        let script = std::str::from_utf8(&files.modules["child.tsx"]).unwrap();
        fs::write(
            root.join("child.tsx"),
            script.replace(
                "push({text})",
                &format!(r#"push({{text:text+"{suffix}"}})"#),
            ),
        )
        .unwrap();
        server.call(
            1,
            &[
                "save",
                &server.address(address),
                "main.tsx",
                "--revision",
                revision,
                "--lock",
                "room.lock",
                "--update-lock",
                "--branch",
                &branch,
            ],
        )
    };
    let second = rehearse(&s, "2", "!");
    assert_ne!(installed["sub_plans"], second["sub_plans"]);
    assert_eq!(second["revision"], 3);
    drop(s);
    let s = Server::start(root, &cli);
    let third = rehearse(&s, "3", "?");
    assert_ne!(second["sub_plans"], third["sub_plans"]);
    assert_eq!(third["revision"], 4);
    let space = s.address(address);
    let merged = s.call(1, &["merge", &space, &branch]);
    assert!(
        s.call(1, &["lineages", &space])
            .to_string()
            .contains(third["plan_hash"].as_str().unwrap()),
        "{merged}"
    );
}
