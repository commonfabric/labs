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

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::plan::{
    ExecutablePlan, PlanHash, Prediction, RelationId, TemplateNode, decode_executable,
    executable_hash,
};
use commonfabric_core_server::directory::system::HOME_ROOT;
use commonfabric_core_server::protocol::*;
use commonfabric_core_store::{
    binding::{Row, SourceFiles, SourcePlan, Store},
    events::PrincipalId,
    schema::RelationKey,
    space::AdminChange,
};
use commonfabric_core_verify::{PlanRejection, PlanSchema, verify_plan};
use futures_util::{SinkExt, StreamExt};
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

/// A board that keeps a card for each entry.
const BOARD: &str = r#"
import {handler, once, pattern, UI, type Default, type InstanceRef, type JSX, type PatternState} from '@commonfabric/pattern-language';
interface Shown {title: string; copy: string; [UI]: JSX.Element}
interface Entry {name: string; card?: InstanceRef<Shown>}
type State = {entries: Default<Entry[], []>};
"#;
/// The rule of a card reads the name that the card was created with.
const WITH_CARD: &str = r#"
type Inside = {name: string; marks: Default<{text: string}[], []>; copy: Default<string, "none">};
const mark = handler<{text: string}, Inside>(({text}, s) => {s.marks.push({text});});
const copy = handler<{text: string}, Inside>(({text}, s) => {s.copy = text;});
const Card = pattern((s: PatternState<Inside>) => {
    const count = s.marks.length;
    const event = count > 0 ? {text: s.name + (count > 1 ? " again" : " marked")} : undefined;
    const send = copy(s);
    const sent = once(send, event, count);
    return {
        title: s.name, copy: s.copy, mark: mark(s), send, pending: sent.pending,
        [UI]: <b>{s.copy}</b>
    };
});
const add = handler<{name: string}, State>(({name}, s) => {
    const card: InstanceRef<Shown> = Card({name});
    s.entries.push({name, card});
});
"#;
const WITHOUT_CARD: &str = r#"
const add = handler<{name: string}, State>(({name}, s) => {s.entries.push({name});});
"#;
const BOARD_PAGE: &str = r#"
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s),
    entries: s.entries.map(e => ({name: e.name, copy: e.card?.copy ?? "no card"})),
}));
"#;

const LIST_ONLY: &str = r#"
import {handler, pattern, type PatternState, type Default} from '@commonfabric/pattern-language';
type State = {notes: Default<{text:string}[],[]>};
const append = handler<{text:string},State>(({text},s) => {s.notes.push({text});});
export const Profile = pattern((s: PatternState<State>) => ({append: append(s), notes: s.notes.length}));
"#;

/// A page that keeps the cards it makes, and shows their number.
const CARDS: &str = r#"
import {handler, pattern, type Default, type InstanceRef, type JSX, type PatternState, UI} from '@commonfabric/pattern-language';
interface Bare {text: string}
interface Shown {text: string; [UI]: JSX.Element}
type CardInput = {title: Default<string,"a card">; rank: Default<number,1>};
export const Card = pattern<CardInput,Shown>((s: PatternState<CardInput>) => ({text: s.title, [UI]: <p>{s.rank}</p>}));
type State = {cards: Default<{piece: InstanceRef<Bare>}[],[]>};
const make = handler<{},State>((_,s) => {
    const piece: InstanceRef<Bare> = Card({});
    s.cards.push({piece});
});
export const Profile = pattern((s: PatternState<State>) => ({
    make: make(s), count: s.cards.length, [UI]: <main>{s.cards.length}</main>
}));
"#;

struct Retained {
    instance: [u8; 32],
    hash: PlanHash,
    view: u32,
    verb: u32,
    relation: RelationKey,
    rows: Vec<Row>,
}

/// Commits what an owner's save of the root commits, with no server to open
/// the result. Returns the hash of `plan`.
fn commit_save(db: &mut Store, plan: &ExecutablePlan, files: &SourceFiles) -> PlanHash {
    let hash = executable_hash(plan).unwrap();
    let source = files.record("fixture").unwrap();
    let (root, batch) = db
        .read(|s| Ok((s.root_instance()?.unwrap(), s.image_positions()?.batch)))
        .unwrap();
    db.install_plans_with_source(
        &[SourcePlan {
            plan,
            entry: &files.entry,
            export: "Profile",
            debug: None,
        }],
        &source,
        Some(files),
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
    hash
}

// Install through the storage boundary while the process is stopped.
// The live listener never accepts an executable from the fixture.
fn retain_rejected(path: &Path) -> Retained {
    let mut db = Store::open(path).unwrap();
    let (root, bytes) = db
        .read(|s| {
            let root = s.root_instance()?.unwrap();
            Ok((root, s.plan_bytes(root.plan)?.unwrap()))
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
    assert_eq!(
        PlanSchema::stored(&plan, root.plan).unwrap_err(),
        PlanRejection::HashMismatch
    );
    let hash = commit_save(&mut db, &plan, &files);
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
        statement: vec![],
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
    assert_value(&read, &expected.into());
}

fn assert_value(read: &serde_json::Value, expected: &serde_json::Value) {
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

/// `ROOT` with an input that `cf home setup` binds to the home's owner.
fn owned() -> String {
    ROOT.replace("import {", "import {type Principal, ")
        .replace("type State = {", "type State = {owner: Principal; ")
}

/// Adds a list and a text field to `source`, and a handler that writes both.
fn listed(source: &str) -> String {
    source
        .replace(
            "type State = {",
            "type State = {notes: Default<{text:string}[],[]>; last: Default<string,\"none\">; ",
        )
        .replace(
            "export const Profile",
            "const append = handler<{text:string},State>(({text},s) => {s.notes.push({text}); s.last = text;});\nexport const Profile",
        )
        .replace(
            "title: s.title,",
            "title: s.title, append: append(s), notes: s.notes.length, last: s.last,",
        )
}

/// `ROOT` with a public title, so that no class of a policy is stored.
fn public() -> String {
    let (start, rest) = ROOT.split_once("Confidential<Default").unwrap();
    let (_, end) = rest.split_once("}]>").unwrap();
    format!("{start}Default<string,\"empty\">{end}")
}

/// Shows the title of `source` to the person who reads it, and a copy of it to
/// person 2 alone.
fn guarded(source: &str) -> String {
    let user = |subject: &str| {
        format!(
            "readonly [{{type: \"https://commonfabric.org/cfc/atom/User\"; subject: {subject};}}]"
        )
    };
    let (mine, other) = (user("CurrentPrincipal"), user(&format!("{:?}", did(2))));
    source
        .replace("import {", "import {type JSX, type Verb, ")
        .replace(
            "(s: PatternState<State>) => ({",
            &format!(
                "(s: PatternState<State>): {{update: Verb<{{}}>; title: Confidential<string, {mine}>; copy: Confidential<string, {other}>; [UI]: JSX.Element}} => ({{\n    copy: s.title,"
            ),
        )
}

/// Compiles `source` against `lock`, or starts a lineage without one.
fn request(source: &str, lock: Option<PlanLock>) -> CompileRequest {
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock_mode: if lock.is_some() {
            LockMode::Update
        } else {
            LockMode::Init
        },
        lock,
        edits: Default::default(),
        limits: Default::default(),
    }
}

/// A space whose owner saves changes to the pattern of its root.
struct RootSpace<'a> {
    server: Server<'a>,
    root: &'a Path,
    path: String,
    lineage: String,
    revision: u64,
}

impl<'a> RootSpace<'a> {
    fn home(root: &'a Path, cli: &'a Path, source: &str) -> Self {
        fs::write(root.join("main.tsx"), source).unwrap();
        let server = Server::start(root, cli);
        let home = server.call(1, &["home", "setup", "main.tsx", "--lock", "profile.lock"]);
        let text = |name: &str| home[name].as_str().unwrap().to_owned();
        Self {
            path: text("address"),
            lineage: text("lineage"),
            server,
            root,
            revision: 1,
        }
    }

    /// Makes a space that is no home, and its root with `bindings`.
    fn bound(root: &'a Path, cli: &'a Path, source: &str, bindings: &str) -> Self {
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request(source, None))
        else {
            panic!("Cannot compile the root")
        };
        let lineage = compiled.updated_lock.lineage.clone();
        let lock = compiled.updated_lock.to_json().unwrap();
        fs::write(root.join("main.tsx"), source).unwrap();
        fs::write(root.join("profile.lock"), lock).unwrap();
        let server = Server::start(root, cli);
        let space = server.call(1, &["create", "--root", &lineage]);
        let path = space["address"].as_str().unwrap().to_owned();
        let save = ["save", &path, "main.tsx", "--first"];
        server.call(1, &[&save[..], &["--lock", "profile.lock"]].concat());
        let instantiate = ["instantiate", &path, &lineage, "--root"];
        server.call(1, &[&instantiate[..], &["--bindings", bindings]].concat());
        Self {
            server,
            root,
            path,
            lineage,
            revision: 1,
        }
    }

    fn restart(self, cli: &'a Path) -> Self {
        self.restart_after(cli, |_, _| ()).0
    }

    /// Restarts the server. `read` sees the space's store and lock between.
    fn restart_after<T>(
        self,
        cli: &'a Path,
        read: impl FnOnce(&Store, &PlanLock) -> T,
    ) -> (Self, T) {
        let Self { server, root, .. } = self;
        drop(server);
        let lock = fs::read_to_string(root.join("profile.lock")).unwrap();
        let db = Store::open(database(root, &self.path)).unwrap();
        let value = read(&db, &PlanLock::parse(&lock).unwrap());
        db.park().unwrap();
        let server = Server::start(root, cli);
        (Self { server, ..self }, value)
    }

    /// Installs `CONSUMER` in another space. Returns the path of its message.
    fn page(&self) -> String {
        fs::write(self.root.join("consumer.tsx"), CONSUMER).unwrap();
        let app = self.server.call(1, &["create"]);
        let app = app["address"].as_str().unwrap();
        let saved = self
            .server
            .call(1, &["save", app, "consumer.tsx", "--first"]);
        let lineage = saved["lineage"].as_str().unwrap();
        let page = self.server.call(1, &["instantiate", app, lineage]);
        format!("{}/message", page["instance"].as_str().unwrap())
    }

    fn save(&mut self, source: &str) -> serde_json::Value {
        fs::write(self.root.join("main.tsx"), source).unwrap();
        let revision = self.revision.to_string();
        let address = self.server.address(&self.path);
        let mut args: Vec<String> = ["save", &address, "main.tsx", "--update-lock", "--lock"]
            .into_iter()
            .chain(["profile.lock", "--revision", &revision])
            .map(Into::into)
            .collect();
        // Nothing continues a name that the source has lost.
        let reply = loop {
            let given: Vec<_> = args.iter().map(String::as_str).collect();
            let output = self.server.command(1, &given).output().unwrap();
            let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            if output.status.success() {
                break reply;
            }
            let asked = reply["diagnostics"][0]["message"].as_str().unwrap();
            let Some((_, rest)) = asked.split_once("confirm renames or retirements in ") else {
                panic!("{reply}")
            };
            let (section, rest) = rest.split_once(" (missing ").unwrap();
            let (missing, _) = rest.split_once(", added ").unwrap();
            let missing: Vec<String> = serde_json::from_str(missing).unwrap();
            assert!(!missing.is_empty(), "{reply}");
            for name in missing {
                args.extend(["--retire".into(), format!("{section}:{name}")]);
            }
        };
        self.revision += 1;
        assert_eq!(reply["revision"], self.revision, "{reply}");
        fs::write(
            self.root.join("profile.lock"),
            reply["lock"].as_str().unwrap(),
        )
        .unwrap();
        reply
    }

    /// Publishes `source` from another space, installs it here as a release
    /// and stops following.
    fn follow_release(&mut self, source: &str) {
        fs::write(self.root.join("main.tsx"), source).unwrap();
        let s = &self.server;
        let home = s.address(&self.path);
        let lineage = &self.lineage;
        let publisher = s.call(1, &["create"]);
        let publisher = publisher["address"].as_str().unwrap();
        let lock = ["--lock", "profile.lock"];
        let release = s.call(
            1,
            &[
                &["save", publisher, "main.tsx", "--first", "--update-lock"][..],
                &lock,
            ]
            .concat(),
        );
        fs::write(
            self.root.join("profile.lock"),
            release["lock"].as_str().unwrap(),
        )
        .unwrap();
        let publish = ["publish", publisher, lineage, "--audience", "everyone"];
        s.call(1, &[&publish[..], &["--offer-source"]].concat());
        let follow = ["follow", &home, lineage, "--source", publisher];
        let settings = ["--mode", "auto", "--hold-ms", "0", "--keep-source"];
        s.call(
            1,
            &[&follow[..], &["--publisher", &did(1)], &settings].concat(),
        );
        s.call(1, &["wake-followers", publisher, lineage]);
        s.call(1, &["unfollow", &home, lineage]);
        self.revision += 1;
    }

    fn export(&self, name: &str) -> String {
        format!("{}/~root/{name}", self.server.address(&self.path))
    }

    fn append(&self, text: &str) {
        let argument = serde_json::json!({ "text": text }).to_string();
        self.server
            .call(1, &["call", &self.export("append"), &argument]);
    }

    fn assert_reads(&self, name: &str, expected: impl Into<serde_json::Value>) {
        let read = self.server.call(1, &["read", &self.export(name)]);
        let fields: Vec<_> = read["edits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|edit| edit["op"] == "update")
            .flat_map(|edit| edit["fields"].as_object().unwrap().values())
            .collect();
        assert_eq!(fields, [&expected.into()], "{name}: {read}");
    }
}

fn an_owner_adds_and_removes_a_list(source: &str, bindings: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let mut home = match bindings {
        Some(bindings) => RootSpace::bound(root, &cli, source, bindings),
        None => RootSpace::home(root, &cli, source),
    };
    home.server.call(1, &["call", &home.export("update"), "{}"]);

    home.save(&listed(source));
    home.assert_reads("title", "Ada");
    home.assert_reads("notes", 0.0);
    home.assert_reads("last", "none");
    home.append("first");
    let mut home = home.restart(&cli);
    home.assert_reads("title", "Ada");
    home.assert_reads("notes", 1.0);
    home.assert_reads("last", "first");
    home.append("second");
    home.assert_reads("notes", 2.0);

    home.save(source);
    home.assert_reads("title", "Ada");
    let mut home = home.restart(&cli);
    home.assert_reads("title", "Ada");

    // A removed list keeps its identifier (LIFE-2), so this one is new.
    home.save(&listed(source));
    home.assert_reads("notes", 0.0);
    let mut home = home.restart(&cli);
    home.assert_reads("title", "Ada");
    home.assert_reads("notes", 0.0);
    home.assert_reads("last", "none");

    // The instance keeps a binding whose input this plan lacks.
    home.save(LIST_ONLY);
    home.assert_reads("notes", 0.0);
    home.append("only");
    let home = home.restart(&cli);
    home.assert_reads("notes", 1.0);
}

#[test]
fn an_owner_adds_and_removes_a_list_in_a_home() {
    an_owner_adds_and_removes_a_list(ROOT, None);
}

#[test]
fn an_owner_adds_and_removes_a_list_in_a_home_with_a_bound_input() {
    an_owner_adds_and_removes_a_list(&owned(), None);
}

#[test]
fn an_owner_adds_and_removes_a_list_in_a_space_with_a_bound_root() {
    an_owner_adds_and_removes_a_list(ROOT, Some(r#"{"title":"Given"}"#));
}

/// Commits a save of `source` to a home while no server runs, and starts one.
fn restart_with<'a>(home: RootSpace<'a>, cli: &'a Path, source: &str) -> RootSpace<'a> {
    let RootSpace {
        server,
        root,
        path,
        lineage,
        revision,
    } = home;
    drop(server);

    let lock = fs::read_to_string(root.join("profile.lock")).unwrap();
    let request = request(source, Some(PlanLock::parse(&lock).unwrap()));
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&request)
    else {
        panic!("Cannot compile the revision")
    };
    let lock = compiled.updated_lock.to_json().unwrap();
    let files = SourceFiles {
        entry: request.entry,
        modules: request
            .modules
            .into_iter()
            .map(|(name, code)| (name, code.into_bytes()))
            .collect(),
        lock: lock.clone().into_bytes(),
    };
    let mut db = Store::open(database(root, &path)).unwrap();
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    commit_save(&mut db, &plan, &files);
    db.park().unwrap();
    fs::write(root.join("profile.lock"), lock).unwrap();

    RootSpace {
        server: Server::start(root, cli),
        root,
        path,
        lineage,
        revision: revision + 1,
    }
}

/// A home can hold a committed save whose plan no server has opened.
#[test]
fn a_home_opens_with_a_list_from_a_save_that_no_server_opened() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let home = RootSpace::home(root, &cli, ROOT);
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    let mut home = restart_with(home, &cli, &listed(ROOT));
    home.assert_reads("title", "Ada");
    home.assert_reads("notes", 0.0);
    home.append("first");
    home.save(&listed(ROOT).replace("Update</button>", "Save</button>"));
    home.assert_reads("notes", 1.0);
}

/// How a revision reaches the store of a home.
enum Arrival {
    Save,
    Release,
    /// The server that took the save stopped before it could open the plan.
    Unopened,
}

/// The first plan has no policy, so its home stores no class for one. A person
/// whom the new policy admits reads the title in the home and through a wish.
fn a_revision_adds_a_policy_to_a_home(arrival: Arrival) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let mut home = RootSpace::home(root, &cli, &public());
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    let page = home.page();
    let source = guarded(&public());
    let mut home = match arrival {
        Arrival::Save => {
            home.save(&source);
            home
        }
        Arrival::Release => {
            home.follow_release(&source);
            home
        }
        Arrival::Unopened => restart_with(home, &cli, &source),
    };
    for _ in 0..2 {
        // The wish comes first, because the home's own page adds the classes.
        let page = home.server.address(&page);
        assert_title(home.server.call(1, &["read", &page]), "Ada");
        home.assert_reads("title", "Ada");
        home = home.restart(&cli);
    }
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    home.save(&public());
    let page = home.server.address(&page);
    assert_title(home.server.call(1, &["read", &page]), "Ada");
}

#[test]
fn an_owner_adds_and_removes_a_policy_in_a_home() {
    a_revision_adds_a_policy_to_a_home(Arrival::Save);
}

#[test]
fn a_followed_release_adds_a_policy_to_a_home() {
    a_revision_adds_a_policy_to_a_home(Arrival::Release);
}

#[test]
fn a_home_opens_with_a_policy_from_a_save_that_no_server_opened() {
    a_revision_adds_a_policy_to_a_home(Arrival::Unopened);
}

#[test]
fn an_owner_removes_state_that_setup_supplied() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let mut home = RootSpace::home(root, &cli, &owned());
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    home.save(ROOT);
    home.assert_reads("title", "Ada");
    let mut home = home.restart(&cli);
    home.assert_reads("title", "Ada");
    // No column of the first plan remains.
    home.save(&listed(ROOT));
    home.save(LIST_ONLY);
    home.assert_reads("notes", 0.0);
    home.append("first");
    let home = home.restart(&cli);
    home.assert_reads("notes", 1.0);
}

/// `ROOT` with a title per person, so that its space shares no field.
fn personal() -> String {
    let (before, rest) = ROOT.split_once("title: Confidential<").unwrap();
    let (_, after) = rest.split_once("]>").unwrap();
    format!("{before}title: PerUser<Default<string,\"empty\">>{after}")
        .replace("import {", "import {type PerUser, ")
}

/// Adds a collection of instances to `source`. Its members are in the
/// interface index, and the root has no column for it.
fn with_pieces(source: &str) -> String {
    source
        .replace("import {", "import {type Members, ")
        .replace(
            "type State = {",
            "type Piece = {name: string};\ntype State = {pieces: Members<Piece>; ",
        )
        .replace(
            "title: s.title,",
            "title: s.title, pieces: s.pieces.map(p => ({name: p.name})),",
        )
}

#[test]
fn an_owner_adds_and_removes_a_collection_of_instances() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let source = personal();
    let mut home = RootSpace::home(root, &cli, &source);
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    home.save(&with_pieces(&source));
    home.assert_reads("title", "Ada");
    let mut home = home.restart(&cli);
    home.assert_reads("title", "Ada");
    // The space shares no other field yet, so no row holds this one.
    home.save(&with_pieces(&listed(&source)));
    home.assert_reads("last", "none");
    home.assert_reads("notes", 0.0);
    home.save(&source);
    let home = home.restart(&cli);
    home.assert_reads("title", "Ada");
}

#[test]
fn an_owner_removes_a_collection_of_instances_that_setup_made() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let source = personal();
    let mut home = RootSpace::home(root, &cli, &with_pieces(&source));
    home.assert_reads("title", "empty");
    home.save(&with_pieces(&listed(&source)));
    home.assert_reads("last", "none");
    home.save(&listed(&source));
    home.append("first");
    home.assert_reads("last", "first");
    let home = home.restart(&cli);
    home.assert_reads("title", "empty");
    home.assert_reads("notes", 1.0);
}

/// Sets up a home whose space shares a collection of instances and other
/// state, which one relation declares.
fn a_home_starts_with_a_collection_beside(source: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let mut home = RootSpace::home(root, &cli, &with_pieces(source));
    home.assert_reads("title", "empty");
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    home.assert_reads("title", "Ada");
    let marked = source
        .replace(
            "type State = {",
            "type State = {mark: Default<string,\"unmarked\">; ",
        )
        .replace("title: s.title,", "title: s.title, mark: s.mark,");
    home.save(&with_pieces(&marked));
    home.assert_reads("mark", "unmarked");
    let home = home.restart(&cli);
    home.assert_reads("title", "Ada");
    home.assert_reads("mark", "unmarked");
}

#[test]
fn a_home_starts_with_a_collection_beside_a_public_title() {
    a_home_starts_with_a_collection_beside(&public());
}

#[test]
fn a_home_starts_with_a_collection_beside_a_title_with_a_policy() {
    a_home_starts_with_a_collection_beside(ROOT);
}

#[test]
fn a_home_starts_with_a_collection_beside_its_bound_owner() {
    a_home_starts_with_a_collection_beside(&owned());
}

#[test]
fn a_home_starts_with_a_collection_beside_a_list_and_a_title() {
    a_home_starts_with_a_collection_beside(&listed(&public()));
}

#[test]
fn a_home_starts_with_a_collection_beside_a_list_and_personal_state() {
    a_home_starts_with_a_collection_beside(&listed(&personal()));
}

/// The refusal comes before setup makes the home, so another root can be set
/// up afterwards.
#[test]
fn setup_names_a_collection_of_instances_that_a_root_cannot_have() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let server = Server::start(root, &cli);
    let one = with_pieces(&personal());
    let several = one
        .replace(
            "pieces: Members<Piece>;",
            "pieces: Members<Piece>; spares: Members<Piece>;",
        )
        .replace(
            "pieces: s.pieces",
            "spares: s.spares.map(p => ({name: p.name})), pieces: s.pieces",
        );
    let scoped = one.replace("Members<Piece>;", "PerUser<Members<Piece>>;");
    let setup = ["home", "setup", "main.tsx"];
    for (source, reason) in [
        (
            &several,
            "the same state has another collection of instances",
        ),
        (&scoped, "the space does not share it"),
    ] {
        fs::write(root.join("main.tsx"), source).unwrap();
        let output = server.command(1, &setup).output().unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let message = reply["message"].as_str().unwrap();
        assert!(
            message.contains(&format!("entry#Profile.pieces: {reason}")),
            "{reply}"
        );
        assert!(!output.status.success());
    }
    fs::write(root.join("main.tsx"), one).unwrap();
    assert_eq!(server.call(1, &setup)["status"], "committed");
}

#[test]
fn a_followed_release_adds_a_list_to_a_home() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let source = personal();
    let mut home = RootSpace::home(root, &cli, &source);
    home.server.call(1, &["call", &home.export("update"), "{}"]);
    let page = home.page();
    assert_title(home.server.call(1, &["read", &page]), "Ada");
    let released = listed(&source);
    home.follow_release(&released);
    home.assert_reads("title", "Ada");
    // No row holds the added field yet, and a wish still reads the title.
    assert_title(home.server.call(1, &["read", &page]), "Ada");
    home.append("first");
    let (mut home, (instance, rows)) = home.restart_after(&cli, |db, lock| {
        let (&relation, _) = lock
            .fields
            .iter()
            .find(|(_, fields)| fields.active.contains_key("last"))
            .unwrap();
        db.read(|s| {
            let root = s.root_instance()?.unwrap();
            let relation = RelationKey {
                lineage: root.lineage,
                relation: RelationId(relation),
            };
            Ok((*root.id.as_bytes(), s.scan_relation(relation)?))
        })
        .unwrap()
    });
    // The state belongs to the home, as the rows that setup stores do.
    let owners: Vec<_> = rows.iter().map(|row| row.owner).collect();
    assert_eq!(owners, [instance]);
    home.assert_reads("notes", 1.0);

    // Adds a list and removes it again, which returns to the released plan.
    // The release's lock does not name the removed list, so opening the home
    // needs the lock of the last save.
    let own = released
        .replace(
            "notes: Default<",
            "marks: Default<{text:string}[],[]>; notes: Default<",
        )
        .replace(
            "notes: s.notes.length,",
            "notes: s.notes.length, marks: s.marks.length,",
        );
    home.save(&own);
    home.assert_reads("marks", 0.0);
    home.save(&released);
    home.assert_reads("notes", 1.0);
    let home = home.restart(&cli);
    home.assert_reads("title", "Ada");
    home.assert_reads("notes", 1.0);
}

/// A branch holds what the space held when it was made. A field that only the
/// space has written since then has its default there.
#[tokio::test(flavor = "multi_thread")]
async fn a_branch_shows_a_home_whose_added_field_was_written_later() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let source = personal();
    let mut home = RootSpace::home(root, &cli, &source);
    let saved = home.save(&listed(&source));
    let position = saved["receipt"]["position"].to_string();
    home.append("first");
    let (home, (instance, view)) = home.restart_after(&cli, |db, lock| {
        let instance = db.read(|s| s.root_instance()).unwrap().unwrap();
        (
            instance.id.as_bytes().to_vec(),
            lock.views.active["entry#Profile.[UI]"],
        )
    });
    let base = home.server.address(&home.path);
    let branch = home.server.call(1, &["branch", &base, &position]);
    let branch = branch["branch"].as_u64().unwrap();
    for scope in [None, Some(branch)] {
        let request = SubscribeMessage {
            sub_id: 3,
            request_id: 1,
            space: SigningKey::from_seed(&[1; 32]).did().digest().to_vec(),
            instance: instance.clone(),
            view,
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
        let bytes = request.encode_scoped(&ReadOptions::default(), scope);
        let mut socket = socket::authenticate_url(format!("{}/ws", home.server.origin), 1).await;
        socket
            .send(Message::Binary(bytes.unwrap().into()))
            .await
            .unwrap();
        let reply = socket::receive(&mut socket).await;
        assert!(
            matches!(reply, ServerMessage::First(_)),
            "{scope:?} {reply:?}"
        );
    }
}

/// Adds a search over texts that a function makes and a part with a plan of its
/// own to a source from `listed`.
fn searched(source: &str) -> String {
    source
        .replace("import {", "import {searchText, ")
        .replace(
            "export const Profile",
            "const Count = pattern((s: PatternState<{count: number}>) => ({[UI]: <b>{s.count}</b>}));\nexport const Profile",
        )
        .replace(
            "title: s.title,",
            "title: s.title, hits: searchText(s.notes.map(n => ({text: `note ${n.text}`})), \"first\", {fields: r => [r.text]}).length,",
        )
        .replace("</button>", "<Count count={s.notes.length}/></button>")
}

/// A space that follows a release keeps the plans of its parts with the release.
#[test]
fn a_followed_release_indexes_texts_that_a_function_makes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let source = personal();
    let mut home = RootSpace::home(root, &cli, &source);
    home.follow_release(&searched(&listed(&source)));
    home.append("first");
    let event = "5a".repeat(32);
    let append = home.export("append");
    let second = [
        "call",
        &append,
        r#"{"text":"the first again"}"#,
        "--event-id",
        &event,
    ];
    home.server.call(1, &second);
    home.assert_reads("notes", 2.0);
    home.assert_reads("hits", 2.0);
    let space = home.server.address(&home.path);
    home.server.call(1, &["undo", &space, &event]);
    home.assert_reads("notes", 1.0);
    home.assert_reads("hits", 1.0);
    let home = home.restart(&cli);
    home.append("first after a restart");
    home.assert_reads("hits", 2.0);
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
    use commonfabric_core_store::space::writer_audit::{WriterChanges, WriterGrant};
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
    fs::write(
        file,
        code.replace("Append", "Post").replace("append", "post"),
    )
    .unwrap();
    let next = s.call(
        1,
        &[
            "save",
            &source,
            "main.tsx",
            "--lock",
            "lock",
            "--update-lock",
            "--retire",
            "handlers:entry#append",
            "--retire",
            "derivedSites:entry#append/row-create:items",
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
        let WriterChanges::V1(edits) = &approval.changes;
        let [edit] = edits.as_slice() else {
            panic!("{edits:?}")
        };
        let [
            WriterGrant::Paired {
                handler: old,
                action,
                ..
            },
        ] = edit.before.as_slice()
        else {
            panic!("{edit:?}")
        };
        assert_eq!(action, "Append");
        assert!(
            matches!(edit.after.as_slice(),
                [WriterGrant::Paired {handler, action, ..}] if handler != old && action == "Post"
            ),
            "{edit:?}"
        );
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

/// Waits until a view shows `text`.
async fn until_shown(
    s: &Server<'_>,
    (space, instance, view): ([u8; 32], [u8; 32], u32),
    text: &str,
) {
    let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let shows = |bytes: &[u8]| bytes.windows(text.len()).any(|part| part == text);
    let tab = socket::authenticate_url(format!("{}/ws", s.origin), 1).await;
    let (mut tab, first) =
        socket::subscription(tab, space.to_vec(), instance.to_vec(), false, view).await;
    let mut shown = shows(&ServerMessage::First(first).encode().unwrap());
    while !shown {
        let update = tokio::time::timeout(std::time::Duration::from_secs(20), tab.next());
        match update.await.expect("The view did not change") {
            Some(Ok(Message::Binary(bytes))) => shown = shows(&bytes),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// The instances that a handler created keep the version that they have
/// (LIFE-15). The space holds that version with the release that brought it.
#[tokio::test]
async fn a_followed_release_keeps_a_card_whose_pattern_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let file = root.join("main.tsx");
    fs::write(&file, format!("{BOARD}{WITH_CARD}{BOARD_PAGE}")).unwrap();
    let s = Server::start(root, &cli);
    let catalog = s.call(1, &["create"]);
    let source = catalog["address"].as_str().unwrap();
    let first = s.call(1, &["save", source, "main.tsx", "--first"]);
    let lineage = first["lineage"].as_str().unwrap();
    let lock = first["lock"].as_str().unwrap();
    fs::write(root.join("lock"), lock).unwrap();
    s.call(1, &["publish", source, lineage, "--audience", "everyone"]);

    let space = s.call(1, &["create"])["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let follow = ["follow", &space, lineage, "--source", source, "--publisher"];
    let settings = ["--mode", "auto", "--hold-ms", "0"];
    s.call(1, &[&follow[..], &[&did(1)], &settings].concat());
    s.wake(source, lineage, &json!({"current":1}));
    let app = s.call(1, &["instantiate", &space, lineage]);
    let app = app["instance"].as_str().unwrap();
    s.call(1, &["call", &format!("{app}/add"), r#"{"name":"one"}"#]);

    // The server that runs keeps the file locked for writing.
    let path = database(root, &space);
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let card: [u8; 32] = db
        .query_row("SELECT id FROM linked_instances", [], |row| row.get(0))
        .unwrap();
    drop(db);
    let id = space.rsplit('/').next().unwrap();
    let id = id
        .parse::<commonfabric_core_identity::MlDsa65Did>()
        .unwrap();
    let view = PlanLock::parse(lock).unwrap().views.active["entry#Card.copy"];
    let copy = (id.digest(), card, view);
    let mark = format!("{space}/cfrow1:{}/mark", hex::encode(card));
    s.call(1, &["call", &mark, r#"{"text":"first"}"#]);
    until_shown(&s, copy, "one marked").await;
    let entries = |s: &Server<'_>| {
        let read = s.call(1, &["read", &s.address(&format!("{app}/entries"))]);
        read["edits"].to_string()
    };
    let shown = entries(&s);
    assert!(shown.contains("one marked"), "{shown}");

    fs::write(&file, format!("{BOARD}{WITHOUT_CARD}{BOARD_PAGE}")).unwrap();
    let save = [
        "save",
        source,
        "main.tsx",
        "--lock",
        "lock",
        "--update-lock",
    ];
    s.call(1, &[&save[..], &["--revision", "1"]].concat());
    s.call(1, &["publish", source, lineage, "--base", "1"]);
    s.wake(source, lineage, &json!({"current":1}));
    let shown = entries(&s);
    assert!(shown.contains("one marked"), "{shown}");
    s.call(1, &["call", &mark, r#"{"text":"second"}"#]);
    until_shown(&s, copy, "one again").await;

    drop(s);
    let s = Server::start(root, &cli);
    let shown = entries(&s);
    assert!(shown.contains("one again"), "{shown}");
    s.call(1, &["call", &s.address(&mark), r#"{"text":"third"}"#]);
    s.call(
        1,
        &[
            "call",
            &s.address(&format!("{app}/add")),
            r#"{"name":"two"}"#,
        ],
    );
    let shown = entries(&s);
    assert!(
        shown.contains("one again") && shown.contains("no card"),
        "{shown}"
    );
}

// The store can contain a verified predecessor whose child identifies a
// gesture by handler alone. Its schema must survive current admission rules.
#[test]
fn save_repairs_an_import_with_a_handler_only_writer() {
    use commonfabric_core_ir::{
        identity::Id,
        plan::{SubPlanTarget, atom_kind},
    };
    use commonfabric_core_store::{
        binding::SourceInstall,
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

/// Checks the number on a page of [`CARDS`], and reads each card at its own
/// address: a list that a root page exports cannot be read with fields of its
/// cards.
fn assert_cards(space: &RootSpace, expected: usize) {
    let count = space.server.call(1, &["read", &space.export("count")]);
    assert_value(&count, &serde_json::json!(expected as f64));
    let page = count["address"].as_str().unwrap();
    let page = page.strip_suffix("/count").unwrap();
    let home = space.server.address(&space.path);
    let listed = space.server.call(1, &["instances", &home]);
    let cards: Vec<_> = listed["edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|edit| edit["op"] == "place" && edit["address"] != page)
        .map(|edit| format!("{}/text", edit["address"].as_str().unwrap()))
        .collect();
    assert_eq!(cards.len(), expected, "{listed}");
    for card in cards {
        assert_title(space.server.call(1, &["read", &card]), "a card");
    }
}

fn make(space: &RootSpace) {
    space.server.call(1, &["call", &space.export("make"), "{}"]);
}

/// A release moves the page and not the cards that it made (LIFE-15).
#[test]
fn a_card_that_a_page_made_stays_a_card_after_a_release() {
    let release = CARDS.replace("<main>", "<main>Cards: ");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = setup(root);
    let mut space = RootSpace::bound(root, &cli, CARDS, "{}");
    // With six cards, one is likely to have a lower ID than the page.
    for _ in 0..6 {
        make(&space);
    }
    assert_cards(&space, 6);
    space.follow_release(&release);
    assert_cards(&space, 6);
    make(&space);
    let space = space.restart(&cli);
    assert_cards(&space, 7);
}

/// A page can make no other card after a release that adds a field to them or
/// changes the type of one. The owner then stops following and saves the released
/// source, the one from before the release, or the released one with another name
/// for the card's pattern.
#[test]
fn an_owner_makes_cards_again_after_a_release_changed_them() {
    let added = CARDS.replace(
        "type CardInput = {",
        "type CardInput = {tone: Default<string,\"calm\">; ",
    );
    let retyped = CARDS.replace("rank: Default<number,1>", "rank: Default<string,\"low\">");
    let renamed = retyped
        .replace("const Card =", "const Ticket =")
        .replace("= Card({})", "= Ticket({})");
    assert_ne!(renamed, retyped);
    for (release, own) in [
        (&added, None),
        (&retyped, Some(CARDS)),
        (&retyped, Some(&*renamed)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cli = setup(root);
        let mut space = RootSpace::bound(root, &cli, CARDS, "{}");
        // With several cards, one is likely to have a lower ID than the page.
        for _ in 0..3 {
            make(&space);
        }
        assert_cards(&space, 3);

        space.follow_release(release);
        let press = ["call", &space.export("make"), "{}"];
        let refused = space.server.command(1, &press).output().unwrap();
        let refused: serde_json::Value = serde_json::from_slice(&refused.stdout).unwrap();
        assert_eq!(refused["class"], "unsupported", "{refused}");
        assert_cards(&space, 3);

        // The space holds the released source and its lock.
        let home = space.server.address(&space.path);
        let page = space.server.call(1, &["resolve", &format!("{home}/~root")]);
        let plan = page["target"]["plan_hash"].as_str().unwrap();
        let released = space.server.call(1, &["source", &home, plan]);
        assert_eq!(released["revision"], space.revision);
        let lock = released["lock"].as_str().unwrap();
        fs::write(root.join("profile.lock"), lock).unwrap();
        let released = released["modules"]["main.tsx"].as_str().unwrap();
        assert_eq!(released, release);

        space.save(own.unwrap_or(released));
        make(&space);
        assert_cards(&space, 4);
        let space = space.restart(&cli);
        assert_cards(&space, 4);
    }
}
