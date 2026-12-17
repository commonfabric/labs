//! T-TGT-15 measures work at the socket, store and live directory boundaries.
#![cfg(not(target_arch = "wasm32"))]
#![allow(dead_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::session::{ClientKind, Control, Open};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
use commonfabric_core_ir::bundle::content_hash;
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

include!("support/signed.rs");
#[path = "support/board.rs"]
mod board;
#[path = "support/bundle.rs"]
mod bundle;
#[path = "support/installed.rs"]
mod installed;
use commonfabric_core_abi::space::arguments;
use commonfabric_core_client::burst::Setter;
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, VerbId, template_hash};
use commonfabric_core_store::binding::Store;
use serde_json::json;

const BOARD: &str = r#"
import {pattern,handler,UI,myRole,type PatternState,type Default,type Wish,type PerSpace,
 type Verb,type Members,type InstanceRef,type TrustedActionWrite,type BlobRef} from "@commonfabric/pattern-language";
interface Pin { pinned: Default<boolean, false> }
const toggle = handler<void, Pin>((_, s) => { s.pinned = !s.pinned; });
export const Note = pattern((s: PatternState<Pin>) => ({
  title: "Note", toggle: toggle(s), [UI]: <strong>{s.pinned ? "Pinned" : "Note"}</strong>
}));
export const Poll = pattern((s: PatternState<Pin>) => ({
  title: "Poll", toggle: toggle(s), [UI]: <strong>{s.pinned ? "Pinned" : "Poll"}</strong>
}));
interface Card { title: string; toggle: Verb<void> }
const Adapter = pattern((s: PatternState<{ item: InstanceRef<Card> }>) => ({
  [UI]: <div>{s.item}</div>
}));
export const Gallery = pattern((s: PatternState<Pin>) => {
  const note = Note({});
  const poll = Poll({});
  return { [UI]: <div><Adapter item={note}/><Adapter item={poll}/></div> };
});
type State={
 title:PerSpace<Default<string,"Room">>;
 saved:TrustedActionWrite<Default<string,"">,typeof send>;
 alias?:Wish<string,"home","alias">;
 items:PerSpace<Default<{rank:number}[],[]>>;
 files:PerSpace<Default<{file:BlobRef}[],[]>>;
 cards:Members<Card>;
 cardTitle:PerSpace<Default<string,"">>;
};
const edit=handler<{value:string},Pick<State,"title">>(({value},s)=>{s.title=value;});
const rename=handler<{value:string},Pick<State,"cardTitle">>(({value},s)=>{s.cardTitle=value;});
const retitle=handler<void,Pick<State,"cardTitle">>((_,s)=>{s.cardTitle="Branch";});
const batch = handler<{items:{rank:number}[]},Pick<State,"items">>(({items},s)=>{
  for (const item of items) s.items.push({rank:item.rank});
});
const attach = handler<{file:BlobRef},Pick<State,"files">>(({file},s)=>{s.files.push({file});});
const send=handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
export default pattern((s:PatternState<State>)=>({
 retitle:retitle(s),rename:rename(s),append:batch(s),attach:attach(s),edit:edit(s),title:s.title,send:send(s),saved:s.saved,
 page:s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50),
 [UI]:<div>{s.title}<cf-input discloses={[s.title]} oncf-submit={send(s)}/>{s.saved}
 <a href="https://example.com">Link</a>
 <span>{s.alias??"Guest"} {myRole()==="owner"?"Owner":"Writer"}</span>
 {s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50).map(item=><span>{item.rank}</span>)}
 {s.files.map(item=><img src={item.file} alt="file"/>)}
 {s.cards.map(card=><span>{card.title}</span>)}
 <button onClick={retitle(s)}>Retitle</button>
 </div>
}));
"#;

const EDITOR: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
type State={title:Default<string,"Room">;saved:TrustedActionWrite<Default<string,"">,typeof send>};
const send=handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
const edit=handler<{value:string},Pick<State,"title">>(({value},s)=>{s.title=value;});
export const Board=pattern((s:PatternState<State>)=>({
 send:send(s),saved:s.saved,edit:edit(s),title:s.title,
 [UI]:<div>{s.title}<cf-input discloses={[s.title]} oncf-submit={send(s)}/>{s.saved}</div>
}));
"#;

async fn setup_board(
    dir: &Path,
    size: u64,
    people: &[u8],
) -> (
    commonfabric_core_compiler::PlanLock,
    ExecutablePlan,
    PlanHash,
) {
    board::seed(
        dir,
        1,
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
 export const Home=pattern((s:PatternState<{}>)=>({alias:"Ada"}));"#,
        &[1],
    );
    let (lock, plan, hash) = board::seed(dir, 7, BOARD, people);
    board::populate(dir, &plan, &lock, size).await;
    fs::write(
        dir.join("creation.json"),
        json!({"endorsed_plans":[hex::encode(hash.0)]}).to_string(),
    )
    .unwrap();
    (lock, plan, hash)
}

fn reviewed(
    first: &FirstMessage,
    session: &wire::Session,
    instance: [u8; 32],
    plan: &ExecutablePlan,
    hash: [u8; 32],
    nonce: u8,
    burst: Option<wire::SealedBurst>,
) -> Vec<u8> {
    use call::Value;
    use commonfabric_core_kernel::trusted::interaction::{
        Binding, Review, discloses_digest, snapshot_digest,
    };
    let handler = plan.interface.reviewed_writers.iter().next().unwrap().0;
    let template = plan
        .templates
        .values()
        .find(|t| t.reviewed(0).is_some())
        .unwrap();
    let template_hash = template_hash(template).unwrap();
    let mut rows = commonfabric_core_protocol::wire::Reader::payload(&first.rows);
    let n = rows.u32().unwrap();
    // The only confirmed storage rows on this surface are the rank window.
    if plan.interface.requires.is_empty() {
        assert_eq!(n, 0);
    } else {
        assert_eq!(n, 50);
        board::check_window(&mut rows);
    }
    let mut positions = json!({"space":first.positions.space});
    let mut rendered_positions = first.positions.space.to_le_bytes().to_vec();
    if let Some(user) = first.positions.user {
        positions["user"] = json!(user);
        rendered_positions.extend(user.to_le_bytes());
    }
    let value = if nonce == 76 { "warm" } else { "committed" };
    let created = now();
    let payload = json!({
        "plan_hash":hex::encode(hash),"template_hash":hex::encode(template_hash),"action_node":"0",
        "instance":hex::encode(instance),"owning_row":hex::encode(instance),"positions":positions,
        "disclosed_digest":hex::encode(content_hash(br#"[["0","Room"]]"#)),
        "user_inputs":{"detail":value},"nonce":hex::encode([nonce;32]),"gesture_time":created
    })
    .to_string();
    let mut path = first.sub_id.to_le_bytes().to_vec();
    path.extend(template.view.0.to_le_bytes());
    path.extend(payload.as_bytes());
    use commonfabric_core_protocol::{
        payload::{Edit, evidence, read_edits},
        wire::Writer,
    };
    let projection = read_edits::<commonfabric_core_protocol::payload::Field>(&mut rows).unwrap();
    rows.finish().unwrap();
    if burst.is_none() {
        let fields = projection
            .values()
            .flatten()
            .filter_map(|e| {
                if let Edit::Update { fields, .. } = e {
                    Some(fields)
                } else {
                    None
                }
            })
            .flat_map(|fields| fields.values().flatten())
            .map(|f| &f.value)
            .collect::<Vec<_>>();
        use commonfabric_core_store::schema::Value as Stored;
        for v in [
            Stored::text(&"Ada".into()),
            Stored::text(&"Note".into()),
            Stored::text(&"Owner".into()),
            Stored::Opaque(vec![]),
        ] {
            assert!(fields.contains(&&Some(v)));
        }
        assert!(
            fields
                .iter()
                .any(|f| matches!(f,Some(Stored::Blob(b)) if b.hash==content_hash(b"board file")))
        );
    }
    let edits = &projection[&(template.view, 0)];
    let column = template.holes.first_key_value().unwrap().1.field.0;
    let mut labels = Writer::payload();
    let mut provenance = template.view.0.to_le_bytes().to_vec();
    for edit in edits {
        match edit {
            Edit::Existence(l) => evidence::encode(&mut labels, l).unwrap(),
            Edit::Update {
                id,
                label: Some(label),
                fields,
                support: None,
            } => {
                evidence::encode(&mut labels, label).unwrap();
                for l in &fields[&column].as_ref().unwrap().labels {
                    evidence::encode(&mut labels, l).unwrap();
                }
                provenance.extend(id.as_bytes());
                provenance.extend(column.to_le_bytes());
            }
            _ => {}
        }
    }
    let shown = [Binding {
        name: b"0",
        value: b"Room",
        label: &labels.finish(),
        provenance: &provenance,
        threshold: &hash,
    }];
    let inputs = [Binding {
        name: b"detail",
        value: value.as_bytes(),
        label: &[],
        provenance: &[],
        threshold: &[],
    }];
    let evidence = Review {
        template_hash,
        action_node: 0,
        path,
        instance_handle: instance.to_vec(),
        row_handle: instance.to_vec(),
        rendered_positions,
        render_seq: first.seq,
        snapshot_digest: snapshot_digest(&shown, sha256).unwrap(),
        discloses_digest: discloses_digest(&shown, sha256).unwrap(),
        inputs_digest: discloses_digest(&inputs, sha256).unwrap(),
    };
    let detail = Value::Record([(0, Value::text(&value.into()))].into());
    let mut signed = wire::Signed {
        request_id: 43,
        session_slot: session.session_slot,
        space: key(if plan.interface.requires.is_empty() {
            10
        } else {
            7
        })
        .public_key()
        .to_vec(),
        signature: vec![],
        body: wire::Body::Invoke(wire::Invocation {
            client_event_id: vec![nonce; 32],
            event_seq: nonce.into(),
            created_at_ms: created,
            branch: None,
            action: wire::Action::Event(Box::new(wire::Event {
                target: wire::Target {
                    instance,
                    handler,
                    owning_row: None,
                },
                plan_hash: hash,
                arguments: arguments(&[(0, detail)].into()).unwrap(),
                authority: wire::Authority::Reviewed(Box::new(evidence)),
                dependencies: vec![],
                session_scope_values: vec![0; 4],
                sealed_burst: burst,
                after_burst_id: None,
            })),
        }),
    };
    signed.signature = key(1)
        .try_sign(
            &signed
                .payload(session.session_anchor, None, sha256)
                .unwrap(),
        )
        .unwrap()[1952..]
        .to_vec();
    signed.encode().unwrap()
}

// Lose the active file after clean shutdown. Both measured retries and
// the departure must survive in the independent journal.
fn check_restore(dir: &Path, backup: &Path) {
    use commonfabric_core_server::directory::Directory;
    let file = installed::path(dir, 7);
    // The durable restore sidecar survives ordinary event retirement.
    let db = rusqlite::Connection::open(&file).unwrap();
    let ingress: i64 = db
        .query_row(
            "SELECT ingress FROM reviewed_origins JOIN events USING(ingress) WHERE retry_key=?",
            [[77u8; 32]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        db.execute("DELETE FROM events WHERE ingress=?", [ingress])
            .unwrap(),
        1
    );
    let retained: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM reviewed_origins WHERE ingress=?)",
            [ingress],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!retained);
    drop(db);
    for ext in ["sqlite", "sqlite-wal", "sqlite-shm"] {
        let path = file.with_extension(ext);
        if path.exists() {
            fs::rename(path, dir.join("lost").with_extension(ext)).unwrap();
        }
    }
    Directory::restore_backup(&dir.join("spaces"), id(7), backup, false).unwrap();
    let db = rusqlite::Connection::open(&file).unwrap();
    let count: usize = db
        .query_row(
            "SELECT count(*) FROM events WHERE retry_key IN (?1,?2) AND outcome IS NOT NULL",
            rusqlite::params![[77u8; 32], [55u8; 32]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
    drop(db);
    let store = Store::open(file).unwrap();
    assert!(store.members().entry(person(2)).is_none());
}

async fn scale(dir: &Path, size: u64, history: u8) -> (u64, u64, usize, usize) {
    let (lock, plan, hash) = setup_board(dir, size, &[1, 2]).await;
    let store = Store::open(installed::path(dir, 7)).unwrap();
    let instance = *store
        .reader()
        .unwrap()
        .read(|s| s.root_instance())
        .unwrap()
        .unwrap()
        .id
        .as_bytes();
    let reserved = commonfabric_core_server::resolve::space_instance(&store).unwrap();
    store.park().unwrap();
    // Grow real authority, consumed administrative nonce and grant histories
    // independently of the measured invocation. Reopen before warming the writer.
    if history > 0 {
        let setup = Server::start(dir, 99).await;
        let mut owner = setup.connect(1).await;
        for n in 0..history {
            commit(
                &mut owner,
                (id(7), *reserved.as_bytes()),
                100 + n,
                SpaceVerb::Grant(person(10 + n), core::Role::Reader),
            )
            .await;
        }
        drop(owner);
        setup.stop().await;
    }
    let server = Server::start(dir, 99).await;
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, first) = socket::subscription(
        browser,
        id(7).to_vec(),
        instance.to_vec(),
        false,
        lock.views.active["entry#default.[UI]"],
    )
    .await;
    let mut rows = commonfabric_core_protocol::wire::Reader::payload(&first.rows);
    assert_eq!(rows.u32().unwrap(), 50);
    assert_eq!(board::check_window(&mut rows), size as f64);
    // Warm the writer epoch, ingress block and restore journal on the live socket.
    measure::start();
    let warm = reviewed(&first, &session, instance, &plan, hash.0, 76, None);
    let frame = FrameMessage::decode_batch(&exchange(&mut browser, warm).await)
        .unwrap()
        .0;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    let initial = measure::take();
    eprintln!(
        "initial reviewed action {} space, {} journal and {} other syncs",
        initial.syncs, initial.journal, initial.other_syncs
    );
    assert_eq!(
        (initial.syncs, initial.journal, initial.other_syncs),
        (4, 8, 4),
        "{initial:?}"
    );
    for n in 0..history {
        let bytes = reviewed(&first, &session, instance, &plan, hash.0, 90 + n, None);
        let frame = FrameMessage::decode_batch(&exchange(&mut browser, bytes).await)
            .unwrap()
            .0;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
    }
    let backup = dir.join("before.sqlite");
    if size == 100 {
        rusqlite::Connection::open(installed::path(dir, 7))
            .unwrap()
            .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
            .unwrap();
    }
    measure::start();
    let bytes = reviewed(&first, &session, instance, &plan, hash.0, 77, None);
    let reply = exchange(&mut browser, bytes).await;
    let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
    let w = measure::take();
    let journal_rows = w.journal_rows;
    let space_rows = w.space_rows;
    eprintln!(
        "journal reads {}, journal rows {journal_rows}, space rows {space_rows}",
        w.journal_reads
    );
    assert!(journal_rows > 0 && space_rows > 0 && w.journal_reads < 128);
    eprintln!(
        "reviewed in one message, {} rows materialized",
        w.materialized
    );
    assert_eq!(w.messages, [41]);
    assert_eq!(w.verifies, 1);
    assert!(w.materialized > 0 && w.materialized < 150);
    assert_eq!((w.syncs, w.journal, w.other_syncs), (1, 1, 0), "{w:?}");
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    let log = fs::read_to_string(std::env::var_os("CF_WORK_LOG").unwrap()).unwrap();
    let event = log
        .lines()
        .rev()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .find(|v| v["request"] == "event")
        .unwrap();
    let mut peer = server.connect(2).await;
    let mut leave = signed(
        &mut peer,
        (id(7), *reserved.as_bytes()),
        55,
        SpaceVerb::Leave,
        2,
    )
    .await;
    let created = now() + 30_000;
    leave.created_at_ms = created as f64;
    measure::start();
    let reply = invoke(&mut peer, leave).await;
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
    let w = measure::take();
    assert_eq!((w.syncs, w.journal, w.other_syncs), (1, 1, 0), "{w:?}");
    assert_retry_window(dir, 7, &[55; 32], created);
    drop((browser, peer));
    exercise_burst(&server, dir, instance, &lock, &plan, hash.0, true).await;
    server.stop().await;
    if size == 100 {
        check_restore(dir, &backup);
    }
    eprintln!("{size} rows {event}, reviewed and leave each 1 space + 1 restore sync");
    assert_eq!(event["writer"]["syncs"], 1);
    let reads = (
        event["rows_read"].as_u64().unwrap(),
        event["writer"]["rows_read"].as_u64().unwrap(),
    );
    let total = reads.0 + reads.1 + (journal_rows + space_rows) as u64;
    assert!(
        reads.0 > 0 && reads.1 > 0 && total < 512,
        "{total} rows read"
    );
    (reads.0, reads.1, journal_rows, space_rows)
}
#[tokio::test]
async fn t_tgt_15_ordinary_and_reviewed_pairs() {
    if !measure::child() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    burst(tmp.path(), true).await;
}

#[tokio::test]
async fn t_tgt_15_reviewed_action_scaling_and_sync_counts() {
    if !measure::child() {
        return;
    }
    let mut baseline = None;
    for size in [100, 1000, 10000] {
        let tmp = tempfile::tempdir().unwrap();
        let reads = scale(tmp.path(), size, 0).await;
        assert_eq!(reads, *baseline.get_or_insert(reads));
    }
}

#[tokio::test]
async fn streaming_journal_reads_are_constant_with_authority_and_claim_history() {
    if !measure::child() {
        return;
    }
    let mut baseline = None;
    for history in [0, 3, 12] {
        let tmp = tempfile::tempdir().unwrap();
        let (_, _, journal, source) = scale(tmp.path(), 100, history).await;
        let reads = (journal, source);
        assert_eq!(reads, *baseline.get_or_insert(reads));
    }
}

async fn instantiate(owner: &mut Socket, target: Space, lock: &[u8]) -> [u8; 32] {
    use call::Value;
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_compiler::PlanLock;

    let lock = PlanLock::parse(std::str::from_utf8(lock).unwrap()).unwrap();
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

    id.as_slice().try_into().unwrap()
}

fn wire_bounds(bytes: &[u8]) {
    for row in [None, Some([42; 32])] {
        let mut frame = wire::Micro::decode(bytes).unwrap();
        let opening = frame.opening.as_mut().unwrap();
        opening.target.owning_row = row;
        opening.after_burst_id = Some([1; 16]);
        let mut sizes = vec![];
        for bound in [256, 36] {
            frame.authenticate(&[5; 32]).unwrap();
            let bytes = frame.encode().unwrap();
            assert_eq!(
                wire::Micro::verified(&bytes, frame.session_slot, &[5; 32]).unwrap(),
                frame
            );
            let size = bytes.len() - frame.step_bytes.len();
            assert!(size <= bound);
            sizes.push(size);
            frame.opening = None;
            frame.burst_seq = 2;
        }
        eprintln!("CONN-2 row-bound {} {sizes:?}", row.is_some());
    }
}

async fn burst(dir: &Path, paired: bool) {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    use commonfabric_core_ir::plan::decode_executable;
    let entry = "main.tsx".to_owned();
    let modules = std::collections::BTreeMap::from([(entry.clone(), EDITOR.to_owned())]);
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
    let lock = compiled.updated_lock.clone();
    let hash = compiled.plan_hash;
    // Pin the lineage before startup so the saved plan has the configured hash.
    let bundle = SourceBundle {
        entry,
        modules,
        lock: Some(compiled.updated_lock.to_json().unwrap().into_bytes()),
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();

    fs::write(
        dir.join("creation.json"),
        json!({"creators":{did(&id(1)):2},"endorsed_plans":[hex::encode(hash)]}).to_string(),
    )
    .unwrap();
    // Count syncs and verifications independently of host scheduling
    // during 32 round trips or a maximum-size debug signature check.
    let config = SessionConfig {
        seal_deadline_ms: 30_000,
        ..Default::default()
    };
    let server = Server::start_with(dir, 99, config).await;
    let (mut owner, target) = setup(&server).await;
    let instance: [u8; 32] = {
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
        let reply = exchange(&mut owner, save.encode_with(&options).unwrap()).await;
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
        assert_eq!(plan_hash, hash);
        instantiate(&mut owner, target, &lock).await
    };

    exercise_burst(&server, dir, instance, &lock, &plan, hash, paired).await;
    server.stop().await;
}

async fn exercise_burst(
    server: &Server,
    dir: &Path,
    instance: [u8; 32],
    lock: &commonfabric_core_compiler::PlanLock,
    plan: &ExecutablePlan,
    hash: [u8; 32],
    paired: bool,
) {
    let (space, name) = if plan.interface.requires.is_empty() {
        (10, "Board")
    } else {
        (7, "default")
    };
    let (browser, session) = signed_socket(server).await;
    let (mut browser, _) = socket::subscription(
        browser,
        id(space).to_vec(),
        instance.to_vec(),
        false,
        lock.views.active[&format!("entry#{name}.title")],
    )
    .await;
    let signer = key(1);
    let target = wire::Target {
        instance,
        handler: lock.exports.active[&format!("verb:entry#{name}.edit")],
        owning_row: None,
    };
    let mut setter = Setter::new(
        session.clone(),
        key(space).public_key(),
        target.clone(),
        hash,
    )
    .unwrap();
    let args = |v: &str| arguments(&[(0, call::Value::text(&v.into()))].into()).unwrap();
    let t = now() + 30_000;
    let warm = setter
        .edit(&signer, t, [1; 16], 2, 1, args("Room"))
        .unwrap();
    let reply = exchange(&mut browser, warm[0].clone()).await;
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    setter.settled([1; 16]);
    let first = if paired {
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 2,
            request_id: 43,
            space: id(space).to_vec(),
            instance: instance.to_vec(),
            view: lock.views.active[&format!("entry#{name}.[UI]")],
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        });
        let ServerMessage::First(f) =
            ServerMessage::decode(&exchange(&mut browser, request.encode().unwrap()).await)
                .unwrap()
        else {
            panic!()
        };
        Some(f)
    } else {
        None
    };
    let mut micros = Vec::new();
    let mut seal = None;
    let count = if paired { 2 } else { 32 };
    for i in 1..=count {
        let mut frames = setter
            .edit(&signer, t + i, [2; 16], 2, 2, args(&format!("Edit {i}")))
            .unwrap();
        if i == 1 && !paired {
            wire_bounds(&frames[0]);
        }
        micros.push(frames.remove(0));
        seal = frames.pop();
    }
    let seal = seal.unwrap_or_else(|| setter.seal(&signer, t + count).unwrap());
    let signed = wire::Signed::decode(&seal).unwrap();
    let wire::Body::Seal { burst, .. } = signed.body else {
        panic!()
    };
    assert_eq!(burst.to_seq, count as u32);
    assert_eq!(signed.signature.len(), 3309);
    // Exclude the request id, space digest, live burst descriptor and seal time.
    let signature = seal.len()
        - (4 + 32
            + 2
            + 16
            + 1
            + 16 * usize::from(burst.after_burst_id.is_some())
            + 32
            + 8
            + 4
            + 32
            + 8);
    let public = signer.public_key();
    assert!(signature <= 3328 && signature + public.len() > 3328);
    assert!(!seal.windows(public.len()).any(|v| v == public));
    eprintln!(
        "indexed signature {signature} bytes, with public key {}",
        signature + public.len()
    );
    let bytes = if paired {
        reviewed(
            first.as_ref().unwrap(),
            &session,
            instance,
            plan,
            hash,
            78,
            Some(wire::SealedBurst::Live(burst)),
        )
    } else {
        seal
    };
    let mut oversized = None;
    if paired && space == 10 {
        // The send alone fits, including its detached signature. Only the
        // second signature pushes this pair over the batch limit.
        let mut large = wire::Signed::decode(&bytes).unwrap();
        let wire::Body::Invoke(invocation) = &mut large.body else {
            panic!()
        };
        let wire::Action::Event(event) = &mut invocation.action else {
            panic!()
        };
        let wire::Authority::Reviewed(review) = &mut event.authority else {
            panic!()
        };
        review
            .path
            .resize(review.path.len() + 9 * 1024 * 1024 - 5000 - bytes.len(), 0);
        large.signature = signer
            .try_sign(&large.payload(session.session_anchor, None, sha256).unwrap())
            .unwrap()[1952..]
            .to_vec();
        oversized = Some(large.encode().unwrap());
        // The same sequence and keys are available when the slot opens.
        let failure = exchange(&mut browser, bytes.clone()).await;
        assert_eq!(
            wire::Failure::decode(&failure).unwrap().reason,
            wire::Reason::ExpiredBurst([2; 16])
        );
    }
    measure::start();
    for micro in micros {
        if space == 7 {
            // A Home-dependent view stays confirmed until settlement.
            browser.send(Message::Binary(micro.into())).await.unwrap();
            continue;
        }
        let preview = exchange(&mut browser, micro).await;
        let (_, marks) = FrameMessage::decode_live(&preview).unwrap();
        assert!(
            !marks.is_empty(),
            "{:?}",
            FrameMessage::decode_batch(&preview)
        );
        assert_eq!(marks[0].kind, LiveKind::Provisional);
    }
    if space == 10 {
        let w = measure::take();
        assert_eq!(w.messages, vec![39; count as usize]);
        assert_eq!(
            (w.syncs, w.journal, w.other_syncs, w.verifies),
            (0, 0, 0, 0)
        );
        if let Some(large) = oversized {
            let reply = exchange(&mut browser, large).await;
            assert_eq!(
                wire::Failure::decode(&reply).unwrap().reason,
                wire::Reason::BudgetBatchPair(9 * 1024 * 1024)
            );
        }
        measure::start();
    }
    let reply = exchange(&mut browser, bytes.clone()).await;
    let (frame, marks) = FrameMessage::decode_live(&reply).unwrap();
    if space == 10 {
        assert!(marks.iter().any(|mark| mark.kind == LiveKind::Sealed));
    } else {
        assert!(!frame.deltas.is_empty(), "{frame:?}");
    }
    let w = measure::take();
    eprintln!(
        "after {count} micros with zero syncs, paired {paired}, {} verification, {} space sync, {} directory bytes",
        w.verifies, w.syncs, w.directory_bytes
    );
    if space == 7 {
        assert_eq!(w.messages, [39, 39, 41]);
    } else {
        assert_eq!(w.messages, [if paired { 41 } else { 40 }]);
    }
    assert_eq!(
        (w.syncs, w.journal, w.other_syncs, w.verifies),
        (1, 0, 0, 1)
    );
    assert_eq!(frame.outcomes.len(), if paired { 2 } else { 1 });
    assert_eq!(frame.outcomes[0].client_event_id, [2; 16]);
    if paired {
        assert_eq!(w.directory_bytes, 0);
        assert_eq!(w.changed, 1);
        assert_eq!(frame.outcomes[1].client_event_id, [78; 32]);
        assert!(
            matches!(&frame.outcomes[1].kind,Outcome::Refused{reason} if reason.class()==call::ReasonClass::Evidence),
            "{frame:?}"
        );
    }
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    if paired {
        let replay = exchange(&mut browser, bytes).await;
        let (replay, _) = FrameMessage::decode_batch(&replay).unwrap();
        assert!(
            replay.outcomes.iter().any(|o| o.client_event_id == [78; 32]
                && matches!(o.kind, Outcome::Refused { .. })),
            "{replay:?}"
        );
        if space == 10 {
            setter.settled([2; 16]);
            let mut seals = vec![];
            for id in [3, 4] {
                let step = setter
                    .edit(
                        &signer,
                        t + u64::from(id),
                        [id; 16],
                        id.into(),
                        id.into(),
                        args(&format!("Step {id}")),
                    )
                    .unwrap();
                let reply = exchange(&mut browser, step[0].clone()).await;
                assert_eq!(
                    FrameMessage::decode_live(&reply).unwrap().1[0].kind,
                    LiveKind::Provisional
                );
                seals.push(setter.seal(&signer, t + u64::from(id)).unwrap());
            }
            let wire::Body::Seal { burst, .. } = wire::Signed::decode(&seals[1]).unwrap().body
            else {
                panic!()
            };
            let blocked = reviewed(
                first.as_ref().unwrap(),
                &session,
                instance,
                plan,
                hash,
                79,
                Some(wire::SealedBurst::Live(burst)),
            );
            let reply = exchange(&mut browser, blocked).await;
            let frame = FrameMessage::decode_batch(&reply).unwrap().0;
            assert!(
                frame
                    .replies
                    .iter()
                    .any(|r| matches!(r.kind, Outcome::Busy { .. })),
                "{frame:?}"
            );
            // Both slots remain usable on the same connection.
            for (id, seal) in [3u8, 4].into_iter().zip(seals) {
                browser.send(Message::Binary(seal.into())).await.unwrap();
                loop {
                    let reply = receive(&mut browser).await;
                    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
                    // Recomputing the successor's preview can send an
                    // additional live delta between the two outcomes.
                    if frame.replies.is_empty() {
                        continue;
                    }
                    assert!(
                        frame.outcomes.iter().any(|o| o.client_event_id == [id; 16]
                            && matches!(o.kind, Outcome::Committed { .. })),
                        "{frame:?}"
                    );
                    break;
                }
            }
            for id in [3, 4] {
                setter.settled([id; 16]);
            }
            let step = setter
                .edit(&signer, t + 5, [5; 16], 5, 5, args("Live"))
                .unwrap();
            let reply = exchange(&mut browser, step[0].clone()).await;
            assert_eq!(
                FrameMessage::decode_live(&reply).unwrap().1[0].kind,
                LiveKind::Provisional
            );
            let wire::Body::Seal { burst, .. } =
                wire::Signed::decode(&setter.seal(&signer, t + 5).unwrap())
                    .unwrap()
                    .body
            else {
                panic!()
            };
            let replay = wire::ReplayBurst {
                burst_id: [6; 16],
                after_burst_id: Some([5; 16]),
                target: target.clone(),
                plan_hash: hash,
                created_at_ms: t + 6,
                coalesced_argument: args("Replay"),
            };
            for (id, burst) in [
                (5u8, wire::SealedBurst::Live(burst)),
                (6, wire::SealedBurst::Replay(replay)),
            ] {
                let mut send = wire::Signed {
                    request_id: 90 + u32::from(id),
                    session_slot: session.session_slot,
                    space: key(space).public_key().to_vec(),
                    signature: vec![],
                    body: wire::Body::Invoke(wire::Invocation {
                        client_event_id: vec![id; 32],
                        event_seq: 90 + u64::from(id),
                        created_at_ms: now(),
                        branch: None,
                        action: wire::Action::Event(Box::new(wire::Event {
                            target: target.clone(),
                            plan_hash: hash,
                            arguments: args("Ordinary"),
                            authority: wire::Authority::Ordinary,
                            dependencies: vec![],
                            session_scope_values: vec![],
                            sealed_burst: Some(burst),
                            after_burst_id: None,
                        })),
                    }),
                };
                send.signature = signer
                    .try_sign(&send.payload(session.session_anchor, None, sha256).unwrap())
                    .unwrap()[1952..]
                    .to_vec();
                let reply = exchange(&mut browser, send.encode().unwrap()).await;
                let frame = FrameMessage::decode_batch(&reply).unwrap().0;
                assert_eq!(frame.outcomes.len(), 2, "{frame:?}");
                assert_eq!(frame.outcomes[0].client_event_id, [id; 16]);
                assert_eq!(frame.outcomes[1].client_event_id, [id; 32]);
                assert!(
                    frame
                        .outcomes
                        .iter()
                        .all(|o| matches!(o.kind, Outcome::Committed { .. })),
                    "{frame:?}"
                );
            }
        }
    }
    drop(browser);

    let db = rusqlite::Connection::open(installed::path(dir, space)).unwrap();
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM events
         WHERE batch=(SELECT batch FROM events WHERE retry_key=?1)
           AND retry_key IN (?1,?2) AND outcome IS NOT NULL",
            rusqlite::params![[2u8; 16], [78u8; 32]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, if paired { 2 } else { 1 });
    assert_retry_window(dir, space, &[2; 16], t + 1);
}

// A client clock ahead of the server extends the batch's retention deadline.
fn assert_retry_window(dir: &Path, space: u8, key: &[u8], created: u64) {
    let db = rusqlite::Connection::open(installed::path(dir, space)).unwrap();
    let through: u64 = db
        .query_row(
            "SELECT through_ms FROM retry_limits JOIN events USING(batch) WHERE retry_key=?1",
            [key],
            |row| row.get(0),
        )
        .unwrap();
    assert!(through >= created + 86_400_000);
}

#[tokio::test]
async fn t_tgt_15_micro_burst_syncs_and_conn2_wire_bounds() {
    if !measure::child() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    burst(tmp.path(), false).await;
}

#[path = "support/measure.rs"]
mod measure;
#[tokio::test]
async fn t_tgt_15_viewer_class_memory_bound() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // Each client keeps its own socket and decoded page alive until the
    // server process has sampled both the space arena and resident pages.
    if let Ok(config) = std::env::var("CF_VIEWER") {
        let (addr, control, principal, request): (SocketAddr, SocketAddr, u8, Vec<u8>) =
            serde_json::from_str(&config).unwrap();
        let (mut tab, welcome) = open_at(addr, principal, vec![], None).await;
        assert!(matches!(welcome, Control::Welcome { .. }));
        let mut signal = tokio::net::TcpStream::connect(control).await.unwrap();
        signal.write_u8(principal).await.unwrap();
        assert_eq!(signal.read_u8().await.unwrap(), 1);
        // Exercise the pool with the baseline principals alone. Each
        // unsubscribe precedes the next request on the same socket.
        if principal <= 2 {
            for _ in 0..commonfabric_core_server::launch::directory_workers().unwrap() {
                assert!(matches!(
                    ServerMessage::decode(&exchange(&mut tab, request.clone()).await),
                    Ok(ServerMessage::First(_))
                ));
                tab.send(Message::Binary(
                    ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 })
                        .encode()
                        .unwrap()
                        .into(),
                ))
                .await
                .unwrap();
            }
        }
        let reply = exchange(&mut tab, request).await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
            panic!("missing page")
        };
        let changes =
            commonfabric_core_protocol::payload::decode_projection(&first.rows, false).unwrap();
        let ranks = changes
            .values()
            .flatten()
            .filter_map(|e| match e {
                commonfabric_core_protocol::payload::Edit::Update { fields, .. } => Some(fields),
                _ => None,
            })
            .flat_map(|fields| fields.values().flatten())
            .filter_map(|field| field.value.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            ranks,
            (9951..=10000)
                .rev()
                .map(|n| commonfabric_core_store::schema::Value::number(n as f64))
                .collect::<Vec<_>>()
        );
        signal.write_u8(1).await.unwrap();
        assert_eq!(signal.read_u8().await.unwrap(), 0);
        return;
    }
    if !measure::child() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (lock, _, _) = setup_board(dir, 10000, &(1..=18).collect::<Vec<_>>()).await;
    let store = Store::open(installed::path(dir, 7)).unwrap();
    let instance = *store
        .reader()
        .unwrap()
        .read(|s| s.root_instance())
        .unwrap()
        .unwrap()
        .id
        .as_bytes();
    store.park().unwrap();
    let server = Server::start(dir, 99).await;
    let view = lock.views.active["entry#default.page"];
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: id(7).to_vec(),
        instance: instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 50,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
    })
    .encode()
    .unwrap();
    let control = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut viewers = Vec::new();
    let mut principals = std::collections::BTreeSet::new();
    for i in 1..=18 {
        assert!(principals.insert(id(i)));
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(
                "CF_VIEWER",
                serde_json::to_string(&(server.addr, control.local_addr().unwrap(), i, &request))
                    .unwrap(),
            )
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let (mut signal, _) = timeout(LIMIT, control.accept()).await.unwrap().unwrap();
        assert_eq!(signal.read_u8().await.unwrap(), i);
        viewers.push((child, signal));
    }
    // Establish transport buffers first. Only the baseline principals have
    // made a view request when we sample the open board.
    let mut before = None;
    for (i, (_, signal)) in viewers.iter_mut().enumerate() {
        if i == 2 {
            before = Some(measure::memory());
        }
        signal.write_u8(1).await.unwrap();
        assert_eq!(signal.read_u8().await.unwrap(), 1);
    }
    let before = before.unwrap();
    let after = measure::memory();
    let arena = after.0.saturating_sub(before.0);
    let rss = after.1.saturating_sub(before.1);
    eprintln!(
        "F42 before {before:?} after {after:?} arena {arena} rss {rss}, per class {:.2} arena {:.2} RSS",
        arena as f64 / 16.,
        rss as f64 / 16.
    );
    assert!(arena <= 16 * 65536 && rss <= 16 * 65536);
    for (mut child, mut signal) in viewers {
        signal.write_u8(0).await.unwrap();
        assert!(child.wait().unwrap().success());
    }
    server.stop().await;
}

fn titles(bytes: &[u8], delta: bool) -> Vec<String> {
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    use commonfabric_core_store::schema::Value;
    let changes = decode_projection(bytes, delta).unwrap();
    changes
        .values()
        .flatten()
        .filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields),
            _ => None,
        })
        .flat_map(|fields| fields.values().flatten())
        .map(|field| match &field.value {
            Some(Value::Text(bytes)) => String::from_utf8(bytes.clone()).unwrap(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn parked_id(n: u32) -> [u8; 32] {
    let mut id = [0; 32];
    id[..2].copy_from_slice(&[0xfa, 0xce]);
    id[28..].copy_from_slice(&n.to_be_bytes());
    id
}

// Clone the checkpoint of an actual bound shelf into distinct parked files.
// Only setup uses a relaxed SQLite connection, before any observation.
fn parked(
    root: &Path,
    source: [u8; 32],
    shelf: [u8; 32],
    export: commonfabric_core_store::watermarks::ExportKey,
) -> HostResult<()> {
    use commonfabric_core_server::directory::{
        catalog::{Catalog, EdgeKind},
        sharded_path,
    };
    use commonfabric_core_store::space::Genesis as Stored;
    use rusqlite::Connection;
    let file = |id| sharded_path(&root.join("data"), id).join("space.sqlite");
    let record = |id| sharded_path(&root.join("records"), id);
    let journal = |id| sharded_path(&root.join("restore"), id);
    let checkpoint = fs::read(journal(shelf))?;
    let entries = root.join("shelf.entries");
    Connection::open(journal(shelf).with_extension("entries"))?
        .execute("VACUUM INTO ?", [entries.to_str().unwrap()])?;
    let template = root.join("shelf.sqlite");
    Connection::open(file(shelf))?.execute("VACUUM INTO ?", [template.to_str().unwrap()])?;
    let db = Connection::open(&template)?;
    let mut genesis: Stored = rmp_serde::from_slice(&db.query_row(
        "SELECT v FROM meta WHERE k='space_genesis'",
        [],
        |r| r.get::<_, Vec<u8>>(0),
    )?)?;
    let mut registration: serde_json::Value = serde_json::from_slice(&fs::read(record(shelf))?)?;
    let catalog = Catalog::open(root, false)?;
    for n in 0u32..1000 {
        let id = parked_id(n);
        fs::create_dir_all(journal(id).parent().unwrap())?;
        fs::write(journal(id), &checkpoint)?;
        fs::copy(&entries, journal(id).with_extension("entries"))?;
        let path = file(id);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::copy(&template, &path)?;
        let copy = Connection::open(&path)?;
        copy.execute_batch("PRAGMA synchronous=OFF;")?;
        genesis.space_id = id;
        assert_eq!(
            copy.execute(
                "UPDATE meta SET v=? WHERE k='space_genesis'",
                [rmp_serde::to_vec(&genesis)?]
            )?,
            1
        );
        let public = Genesis {
            space_id: id,
            first_owner: genesis.first_owner.0,
            created_at_ms: genesis.created_at_ms as u64,
            root: None,
            signature: vec![],
        };
        registration["Active"]["genesis"] = json!(content_hash(&public.signing_bytes()));
        fs::create_dir_all(record(id).parent().unwrap())?;
        fs::write(record(id), serde_json::to_vec(&registration)?)?;
        catalog.replace_dependencies(
            id,
            &[(source, EdgeKind::DerivedExport)],
            &[(source, export)],
        )?;
    }
    assert_eq!(catalog.parked_consumers(source, export)?, 1000);
    assert!(catalog.parked_wakes(source)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn t_tgt_15_hot_diamond_and_parked_consumers() -> HostResult<()> {
    if !measure::child() {
        return Ok(());
    }
    use commonfabric_core_client::{
        Address, Client, Condition, Credentials, Entity, Journal, Save, SourceBundle, at,
        parse_lenient, space,
    };
    async fn install(client: &mut Client, n: u8, text: &str) -> HostResult<Address> {
        let created = client.create(false, None, [n; 32]).await?;
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None)?;
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), text.into())].into(),
                lock: None,
            },
            condition: Condition::First,
            check: false,
            update_lock: false,
            edits: vec![],
            event_id: [n + 1; 32],
        };
        let saved = client.send_save(&base, save).await?;
        assert_eq!(saved["status"], "committed", "{saved}");
        let verb = at(&base, Entity::SpaceInstance, vec!["instantiate".into()])?;
        let args = json!({"lineage":saved["lineage"], "bindings":{}, "root":false});
        let app = client
            .call(&verb, args, [n + 2; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(app["status"], "committed", "{app}");
        Ok(parse_lenient(app["instance"].as_str().unwrap(), None)?)
    }

    const SHELF: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default} from "@commonfabric/pattern-language";
type Entry={piece:InstanceRef<{title:string}>};
type State={entries:Default<Entry[],[]>};
const append=handler<Entry,State>(({piece},s)=>{s.entries.push({piece});});
export const Shelf=pattern((s:PatternState<State>)=>({
    append:append(s),title:s.entries.map(row=>row.piece.title).at(0)??"Empty"
}));
"#;

    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("creation.json"),
        json!({"creators":{did(&id(1)):5}}).to_string(),
    )?;
    let server = Server::start(root.path(), 99).await;
    let endpoint = format!("ws://{}", server.addr);
    let mut client = Client::connect(
        &endpoint,
        Arc::new(Credentials {
            signer: key(1),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(root.path().join("journal")),
        None,
    )
    .await?;

    let leaf = install(
        &mut client,
        14,
        r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State={name:Default<string,"Before">};
const rename=handler<void,State>((_,s)=>{s.name="After";});
export const Note=pattern((s:PatternState<State>)=>({rename:rename(s),title:s.name}));
"#,
    )
    .await?;
    let shelves = [
        install(&mut client, 10, SHELF).await?,
        install(&mut client, 17, SHELF).await?,
    ];
    let top = install(
        &mut client,
        20,
        &SHELF.replace(
            "title:s.entries.map(row=>row.piece.title).at(0)??\"Empty\"",
            "headings:s.entries.map(row=>row.piece.title)",
        ),
    )
    .await?;
    for (i, (dest, provider)) in [
        (&shelves[0], &leaf),
        (&shelves[1], &leaf),
        (&top, &shelves[0]),
        (&top, &shelves[1]),
    ]
    .into_iter()
    .enumerate()
    {
        let append = parse_lenient(&format!("{dest}/append"), None)?;
        let reply = client
            .call(
                &append,
                json!({"piece":provider.to_string()}),
                [30 + i as u8; 32],
                &mut |_| Ok(false),
            )
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let mut tabs = vec![];
    let mut export = None;
    let mut shelf_view = None;
    for (i, address) in [&leaf, &shelves[0], &shelves[1], &top]
        .into_iter()
        .enumerate()
    {
        let name = if i == 3 { "headings" } else { "title" };
        let view = client
            .describe_labeled(address)
            .await?
            .exports
            .into_iter()
            .find(|e| e.name == name)
            .unwrap()
            .id;
        let Some(Entity::Row(instance)) = address.entity() else {
            panic!()
        };
        if i == 1 {
            shelf_view = Some((*instance, view));
        }
        let mut tab = server.connect(1).await;
        let first = subscribe(&mut tab, (space(address)?, *instance), view).await;
        let count = if i == 3 { 2 } else { 1 };
        assert_eq!(titles(&first.rows, false), vec!["Before"; count]);
        tabs.push((tab, count));
        if i == 0 {
            export = Some(commonfabric_core_store::watermarks::ExportKey {
                instance: *instance,
                export: view.into(),
                params_digest: [0; 32],
            });
        }
    }
    parked(
        &root.path().join("spaces"),
        space(&leaf)?,
        space(&shelves[0])?,
        export.unwrap(),
    )?;
    let rename = parse_lenient(&format!("{leaf}/rename"), None)?;
    measure::start();
    let reply = client
        .call(&rename, json!({}), [57; 32], &mut |_| Ok(false))
        .await?;
    assert_eq!(reply["status"], "committed", "{reply}");
    for (tab, count) in &mut tabs {
        let frame = FrameMessage::decode_batch(&receive(tab).await).unwrap().0;
        assert_eq!(frame.deltas.len(), 1);
        assert_eq!(titles(&frame.deltas[0].delta, true), vec!["After"; *count]);
    }
    let a = space(&top)?;
    let w = measure::take();

    let evaluated = w.refreshes.iter().filter(|&&v| v == a).count();
    eprintln!(
        "diamond evaluations {evaluated}, wakes {}, parked reads {}, bytes {}",
        w.wakes.len(),
        w.parked_reads,
        w.parked_bytes
    );
    assert_eq!(
        (evaluated, w.wakes.len(), w.parked_reads, w.parked_bytes),
        (1, 0, 0, 0)
    );
    let (instance, view) = shelf_view.unwrap();
    for n in [0, 499, 999] {
        let mut tab = server.connect(1).await;
        let first = subscribe(&mut tab, (parked_id(n), instance), view).await;
        assert_eq!(titles(&first.rows, false), ["After"]);
    }
    drop((tabs, client));
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn configured_members_require_independent_local_authority_and_clearance() -> HostResult<()> {
    use commonfabric_core_identity::{Covered, ReadDelegation, ReadsFor, Role, Scope};
    use commonfabric_core_ir::{
        identity::Id,
        plan::{FieldId, LineageId},
    };
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::{
        instances::InterfaceCell, labels::LabelStore, schema::key::Kind,
    };
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let (lock, _, _) = setup_board(dir, 0, &[1, 2]).await;
    let mut db = Store::open(installed::path(dir, 7))?;
    let instance = *db
        .reader()?
        .read(|s| s.root_instance())?
        .unwrap()
        .id
        .as_bytes();
    let collection = Id::from_bytes([8; 32]);
    let member = db.configured_instance(LineageId([10; 32]))?;
    let mut row = db
        .reader()?
        .read(|s| s.interface_row(collection, member))?
        .unwrap();
    let (&field, InterfaceCell::Value(title)) = row.fields.iter_mut().next().unwrap() else {
        panic!()
    };
    title.label = LabelStore::open(&db)?.intern_labels(
        &mut db,
        &[Label {
            confidentiality: vec![vec![Atom::User(did(&id(1)))]],
            ..Default::default()
        }],
    )?[0];
    title.value = commonfabric_core_store::schema::Value::text(&"Secret note".into());
    db.write(|w| {
        w.put_interface(
            collection,
            member,
            &row,
            &[(FieldId(field), Kind::Text)].into(),
            &[],
        )
    })?;

    db.park()?;
    let server = Server::start(dir, 99).await;
    let url = format!("ws://{}/ws", server.addr);
    let request = subscription(id(7), instance, lock.views.active["entry#default.[UI]"]);
    let mut owner = socket::authenticate_url(url.clone(), 1).await;
    let reply = exchange(&mut owner, request.clone()).await;
    let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
        panic!()
    };
    let values =
        commonfabric_core_protocol::payload::decode_projection(&first.rows, false).unwrap();
    let secret = commonfabric_core_store::schema::Value::text(&"Secret note".into());
    assert!(
        values.values().flatten().any(|edit| {
            let commonfabric_core_protocol::payload::Edit::Update { fields, .. } = edit else {
                return false;
            };
            fields
                .values()
                .flatten()
                .any(|field| field.value.as_ref() == Some(&secret))
        }),
        "{values:?}"
    );
    let grant = ReadDelegation::issue(
        &key(1),
        key(2).did().clone(),
        ReadsFor,
        Scope {
            spaces: Covered::Only(vec![key(1).did().clone()]),
            role: Role::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads: None,
        },
        now() - 1000,
        Some(now() + 60000),
    )
    .unwrap()
    .encode()
    .unwrap();
    let (mut viewer, _) = socket::open_with_reader(
        url.clone(),
        2,
        ClientKind::Engine(commonfabric_core_abi::session::CoreSupport {
            formats: vec![1],
            profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
        }),
        Some(&grant),
    )
    .await;
    let reply = exchange(&mut viewer, request.clone()).await;
    assert!(
        matches!(ServerMessage::decode(&reply), Ok(ServerMessage::Refusal(_))),
        "{:?}",
        ServerMessage::decode(&reply)
    );
    let local = ReadDelegation::issue(
        &key(1),
        key(3).did().clone(),
        ReadsFor,
        Scope {
            spaces: Covered::Only(vec![key(7).did().clone()]),
            role: Role::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads: None,
        },
        now() - 1000,
        Some(now() + 60000),
    )
    .unwrap()
    .encode()
    .unwrap();
    let engine = ClientKind::Engine(commonfabric_core_abi::session::CoreSupport {
        formats: vec![1],
        profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
    });
    let (mut delegated, _) = socket::open_with_reader(url, 3, engine.clone(), Some(&local)).await;
    let reply = exchange(&mut delegated, request.clone()).await;
    assert!(
        matches!(ServerMessage::decode(&reply), Ok(ServerMessage::First(_))),
        "{:?}",
        ServerMessage::decode(&reply)
    );
    drop(delegated);
    drop((owner, viewer));
    server.stop().await;

    // The profile clears the field but only the delegator belongs to the space.
    let mut db = Store::open(installed::path(dir, 7))?;
    let InterfaceCell::Value(title) = row.fields.get_mut(&field).unwrap() else {
        panic!()
    };
    title.label = LabelStore::open(&db)?.intern_labels(
        &mut db,
        &[Label {
            confidentiality: vec![vec![Atom::User(did(&id(3)))]],
            ..Default::default()
        }],
    )?[0];
    db.write(|w| {
        w.put_interface(
            collection,
            member,
            &row,
            &[(FieldId(field), Kind::Text)].into(),
            &[],
        )
    })?;
    db.park()?;
    let server = Server::start(dir, 99).await;
    let (mut viewer, _) =
        socket::open_with_reader(format!("ws://{}/ws", server.addr), 3, engine, Some(&local)).await;
    let reply = exchange(&mut viewer, request).await;
    assert!(
        matches!(ServerMessage::decode(&reply), Ok(ServerMessage::Refusal(_))),
        "{:?}",
        ServerMessage::decode(&reply)
    );
    drop(viewer);
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn configured_members_follow_the_fork_and_its_private_edits() -> HostResult<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let (lock, plan, hash) = setup_board(dir, 0, &[1]).await;
    let db = Store::open(installed::path(dir, 7))?;
    let instance = *db
        .reader()?
        .read(|s| s.root_instance())?
        .unwrap()
        .id
        .as_bytes();
    let target = (
        id(7),
        *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes(),
    );
    let position = db.reader()?.read(|s| Ok(s.image_positions()?.batch))?;
    db.park()?;
    let server = Server::start(dir, 99).await;
    let mut admin = server.connect(1).await;
    let fork = event(
        target,
        80,
        SpaceVerbId::Branch,
        arguments(&[(1, call::Value::Bytes(position.to_le_bytes().to_vec()))].into()).unwrap(),
        None,
    );
    let frame = invoke(&mut admin, fork).await;
    let Outcome::Receipt(r) = &frame.replies[0].kind else {
        panic!("{frame:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(call::Value::Bytes(bytes)),
        ..
    } = &r.disposition
    else {
        panic!("{frame:?}")
    };
    let branch = Some(u64::from_le_bytes(bytes.as_slice().try_into()?));
    let request = ClientMessage::decode(&subscription(
        id(7),
        instance,
        lock.views.active["entry#default.[UI]"],
    ))
    .unwrap();
    let check = |scope, expected: &'static str| {
        let url = format!("ws://{}/ws", server.addr);
        let bytes = request.encode_scoped(scope).unwrap();
        async move {
            let mut tab = socket::authenticate_url(url, 1).await;
            let reply = exchange(&mut tab, bytes).await;
            let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
                panic!("{:?}", ServerMessage::decode(&reply))
            };
            let values =
                commonfabric_core_protocol::payload::decode_projection(&first.rows, false).unwrap();
            let title = commonfabric_core_store::schema::Value::text(&expected.into());
            assert!(
                values.values().flatten().any(|edit| {
                    let commonfabric_core_protocol::payload::Edit::Update { fields, .. } = edit
                    else {
                        return false;
                    };
                    fields
                        .values()
                        .flatten()
                        .any(|f| f.value.as_ref() == Some(&title))
                }),
                "missing {expected} in {values:?}"
            );
        }
    };
    let rename = |n, name: &str, scope: Option<u64>| {
        let mut edit = event(
            (id(7), instance),
            n,
            SpaceVerbId::Branch,
            arguments(&[(0, call::Value::text(&name.into()))].into()).unwrap(),
            None,
        );
        let verb = lock.exports.active["verb:entry#default.rename"];
        edit.handler = if scope.is_some() {
            edit.session_values = vec![0; 4];
            edit.arguments = arguments(&Default::default()).unwrap();
            let retitle = lock.exports.active["verb:entry#default.retitle"];
            let handler = plan.interface.verbs[&VerbId(retitle)].handler;
            assert!(plan.handlers[&handler].bound);
            handler.0
        } else {
            verb
        };
        edit.plan = scope.map(|_| hash.0);
        ClientMessage::Event(edit).encode_scoped(scope).unwrap()
    };
    for (n, name, scope) in [(81, "Main", None), (82, "Branch", branch)] {
        let reply = if scope.is_some() {
            let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
            let first = exchange(&mut tab, request.encode_scoped(scope).unwrap()).await;
            assert!(matches!(
                ServerMessage::decode(&first),
                Ok(ServerMessage::First(_))
            ));
            exchange(&mut tab, rename(n, name, scope)).await
        } else {
            exchange(&mut admin, rename(n, name, scope)).await
        };
        let frame = FrameMessage::decode_batch(&reply).unwrap().0;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
        check(None, "Main").await;
        check(branch, if scope.is_none() { "Note" } else { "Branch" }).await;
    }
    drop(admin);
    server.stop().await;
    Ok(())
}
