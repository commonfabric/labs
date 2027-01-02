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
        open_proof,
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
 saved:TrustedActionWrite<Default<string,"">,typeof send,"Send","Room">;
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
 [UI]:<div>{s.title}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send" discloses={[s.title]} oncf-submit={send(s)}/>{s.saved}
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
type State={title:Default<string,"Room">;saved:TrustedActionWrite<Default<string,"">,typeof send,"Send","Room">;
 notes:Default<{key:string;at:{day:number}}[],[]>;found:Default<string,"">};
const send=handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
const edit=handler<{value:string},Pick<State,"title">>(({value},s)=>{s.title=value;});
const find=handler<{value:string},Pick<State,"notes"|"found">>(({value},s)=>{
 s.found=s.notes.find(n=>n.key===value)===undefined?"nothing":value;
});
export const Board=pattern((s:PatternState<State>)=>({
 send:send(s),saved:s.saved,edit:edit(s),title:s.title,find:find(s),
 [UI]:<div>{s.title}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send" discloses={[s.title]} oncf-submit={send(s)}/>{s.saved}</div>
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
    setup_source(dir, size, people, 1, BOARD).await
}

async fn setup_source(
    dir: &Path,
    size: u64,
    people: &[u8],
    members: u8,
    source: &str,
) -> (
    commonfabric_core_compiler::PlanLock,
    ExecutablePlan,
    PlanHash,
) {
    for &person in people {
        board::seed(
            dir,
            person,
            r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
 export const Home=pattern((s:PatternState<{}>)=>({alias:"Ada"}));"#,
            &[person],
        );
    }
    let (lock, plan, hash) = board::seed_members(dir, 7, source, people, members);
    board::populate_members(dir, &plan, &lock, size, members).await;
    fs::write(dir.join("creation.json"), "{}").unwrap();
    (lock, plan, hash)
}

fn reviewed(
    first: &FirstMessage,
    session: &wire::Session,
    instance: [u8; 32],
    plan: &ExecutablePlan,
    hash: [u8; 32],
    nonce: u64,
    burst: Option<wire::SealedBurst>,
) -> Vec<u8> {
    reviewed_with_card((first, "Note"), session, instance, plan, hash, nonce, burst)
}

fn reviewed_with_card(
    (first, card): (&FirstMessage, &str),
    session: &wire::Session,
    instance: [u8; 32],
    plan: &ExecutablePlan,
    hash: [u8; 32],
    nonce: u64,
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
    use commonfabric_core_ir::plan::{RefKind, TypeDef};
    let board = plan.inputs.values().any(|input| {
        matches!(
            plan.types[input.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Members { .. }
            }
        )
    });
    // Only the board with configured cards has a rank window.
    if !board {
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
    let key_bytes = if nonce <= 255 {
        [nonce as u8; 32]
    } else {
        sha256(&nonce.to_le_bytes())
    };
    let large;
    let value = match nonce {
        76 | 90..=102 => "warm",
        250 => {
            large = "large reviewed input ".repeat(1024);
            &large
        }
        _ => "committed",
    };
    let projection = read_edits::<commonfabric_core_protocol::payload::Field>(&mut rows).unwrap();
    rows.finish().unwrap();
    let (&(_, slot), edits) = projection
        .iter()
        .find(|((view, _), _)| *view == template.view)
        .unwrap();
    let owner = if slot == 0 {
        instance
    } else {
        edits
            .iter()
            .find_map(|edit| match edit {
                Edit::Update { id, .. } => Some(*id.as_bytes()),
                _ => None,
            })
            .unwrap()
    };
    let commonfabric_core_ir::plan::EventBindingTarget::Reviewed { discloses, .. } =
        &template.reviewed(0).unwrap().target
    else {
        unreachable!()
    };
    let hole = discloses.iter().next().unwrap();
    let name = hole.0.to_string();
    let column = template.holes[hole].field.0;
    let shown_title = edits
        .iter()
        .find_map(|edit| {
            let Edit::Update { fields, .. } = edit else {
                return None;
            };
            let commonfabric_core_store::schema::Value::Text(bytes) =
                fields.get(&column)?.as_ref()?.value.as_ref()?
            else {
                return None;
            };
            Some(std::str::from_utf8(bytes).unwrap())
        })
        .unwrap();
    let disclosure = json!([[name, shown_title]]).to_string();
    let created = now();
    let payload = json!({
        "plan_hash":hex::encode(hash),"template_hash":hex::encode(template_hash),"action_node":"0",
        "instance":hex::encode(instance),"owning_row":hex::encode(owner),"positions":positions,
        "disclosed_digest":hex::encode(content_hash(disclosure.as_bytes())),
        "user_inputs":{"detail":value},"nonce":hex::encode(key_bytes),"gesture_time":created
    })
    .to_string();
    let payload = payload.replacen("large reviewed input", r"\u006carge reviewed input", 1);
    let mut path = first.sub_id.to_le_bytes().to_vec();
    let root = projection.keys().find(|(_, slot)| *slot == 0).unwrap().0;
    path.extend(root.0.to_le_bytes());
    path.extend(payload.as_bytes());
    use commonfabric_core_protocol::{
        payload::{Edit, evidence, read_edits},
        wire::Writer,
    };
    if board && burst.is_none() {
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
            Stored::text(&card.into()),
            Stored::text(&"Owner".into()),
            Stored::Opaque(b"https://example.com".to_vec()),
        ] {
            assert!(fields.contains(&&Some(v)));
        }
        assert!(
            fields
                .iter()
                .any(|f| matches!(f,Some(Stored::Blob(b)) if b.hash==content_hash(b"board file")))
        );
    }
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
        name: name.as_bytes(),
        value: shown_title.as_bytes(),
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
        row_handle: owner.to_vec(),
        rendered_positions,
        render_seq: first.seq,
        snapshot_digest: snapshot_digest(&shown, sha256).unwrap(),
        discloses_digest: discloses_digest(&shown, sha256).unwrap(),
        inputs_digest: discloses_digest(&inputs, sha256).unwrap(),
        acts: vec![],
    };
    let detail = Value::Record([(0, Value::text(&value.into()))].into());
    let mut signed = wire::Signed {
        request_id: 43,
        session_slot: session.session_slot,
        space: key(if board { 7 } else { 10 }).public_key().to_vec(),
        signature: vec![],
        body: wire::Body::Invoke(wire::Invocation {
            client_event_id: key_bytes.to_vec(),
            event_seq: nonce,
            created_at_ms: created,
            branch: None,
            action: wire::Action::Event(Box::new(wire::Event {
                target: wire::Target {
                    instance,
                    handler,
                    owning_row: (owner != instance).then_some(owner),
                },
                plan_hash: hash,
                arguments: arguments(&[(0, detail)].into()).unwrap(),
                authority: wire::Authority::Reviewed(Box::new(evidence)),
                dependencies: vec![],
                session_scope_values: vec![0; 4],
                sealed_burst: burst,
                after_burst_id: None,
                statement: vec![],
            })),
        }),
    };
    signed.signature = key(1)
        .try_sign_cose(
            &signed
                .payload(session.session_anchor, None, sha256)
                .unwrap(),
        )
        .unwrap()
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

async fn scale(
    dir: &Path,
    size: u64,
    history: u8,
    claims: u8,
    members: u8,
) -> (u64, u64, usize, usize, usize, usize) {
    let source = BOARD
        .replace(
            "cards:Members<Card>;",
            "cards:Members<Card>; archive:Members<Card>;",
        )
        .replace(
            "page:s.items",
            "archive:s.archive.map(card=>card.title),page:s.items",
        );
    let (lock, plan, hash) = setup_source(dir, size, &[1, 2], members, &source).await;
    let mut store = Store::open(installed::path(dir, 7)).unwrap();
    if history > 0 {
        use commonfabric_core_store::labels::{Grant, LabelStore};
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                for n in 1..=history {
                    tx.record_grant(Grant {
                        id: [n; 32],
                        kind: "release".into(),
                        resource: [n; 32],
                        grantee: commonfabric_core_kernel::Atom::User(did(&id(1))),
                        deadline: None,
                    })?;
                }
                Ok(())
            })
            .unwrap();
    }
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
    // Keep periodic file collection outside the measured invocation.
    fs::write(
        dir.join("spaces/parking.json"),
        r#"{"idle_ms":30000,"sweep_ms":60000}"#,
    )
    .unwrap();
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
    // The engine mount already acquired the queue's writer epoch.
    assert_eq!(
        (initial.syncs, initial.journal, initial.other_syncs),
        (1, if history == 0 { 5 } else { 2 }, 2),
        "{initial:?}"
    );
    // The first receipt installs the repair index. Check the first warm
    // append as readers refresh their schema, then compare steady-state work.
    for n in 0..=claims {
        measure::start();
        let bytes = reviewed(
            &first,
            &session,
            instance,
            &plan,
            hash.0,
            90 + u64::from(n),
            None,
        );
        let frame = FrameMessage::decode_batch(&exchange(&mut browser, bytes).await)
            .unwrap()
            .0;
        let work = measure::take();
        assert_eq!((work.journal_rows, work.space_rows), (6, 4));
        assert_eq!((work.syncs, work.journal, work.other_syncs), (1, 1, 0));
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
    assert_eq!((journal_rows, space_rows), (6, 4));
    assert!(w.journal_reads < 128);
    // The independent check reads and materializes each item once. Subtract
    // that scan so the same limits and scaling checks apply in both modes.
    let scan = if std::env::var_os("CF_CHECK_LOADS").is_some() {
        size
    } else {
        0
    };
    let measured = (
        w.all_space_rows.checked_sub(scan as usize).unwrap(),
        w.materialized.checked_sub(scan as usize).unwrap(),
    );
    assert!(measured.0 + journal_rows <= 1340, "{w:?}");
    eprintln!("space rows and materialized rows excluding the check scan {measured:?}");
    eprintln!(
        "reviewed in one message, {} rows materialized",
        w.materialized
    );
    assert_eq!(w.messages, [41]);
    assert_eq!(w.verifies, 1);
    assert!(measured.1 > 0 && measured.1 < 150);
    assert_eq!((w.syncs, w.journal, w.other_syncs), (1, 1, 0), "{w:?}");
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    let mut peer = server.connect(2).await;
    let mut leave = signed(
        &mut peer,
        (id(7), *reserved.as_bytes()),
        55,
        SpaceVerb::Leave,
        2,
    )
    .await;
    // The server writes the line of the reviewed event when the event's turn
    // ends, which can be after the answer. The review of the next event took a
    // later turn of the space.
    let log = fs::read_to_string(std::env::var_os("CF_WORK_LOG").unwrap()).unwrap();
    let event = log
        .lines()
        .rev()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .find(|v| v["request"] == "event")
        .unwrap();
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
        event["rows_read"]
            .as_u64()
            .unwrap()
            .checked_sub(scan)
            .unwrap(),
        event["writer"]["rows_read"].as_u64().unwrap(),
    );
    let total = reads.0 + reads.1 + (journal_rows + space_rows) as u64;
    assert!(
        reads.0 > 0 && reads.1 > 0 && total < 512,
        "{total} rows read"
    );
    (
        reads.0,
        reads.1,
        journal_rows,
        space_rows,
        measured.0,
        measured.1,
    )
}

// The browser signs the rendered action directly, without requesting a nonce.
#[tokio::test]
async fn direct_signed_action_uses_the_installed_template() -> HostResult<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (lock, plan, hash) = setup_board(dir, 100, &[1]).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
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
    let signed = reviewed(&first, &session, instance, &plan, hash.0, 77, None);
    let frame = FrameMessage::decode_batch(&exchange(&mut browser, signed).await)?.0;
    let outcome = &frame.outcomes[0].kind;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{frame:?}");
    drop(browser);
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn t_tgt_15_ordinary_and_reviewed_pairs() {
    if !measure::child() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    burst(tmp.path(), true).await;
    assert_original_disclosure(tmp.path(), 10, 78, 1, b"Room").unwrap();
}

#[tokio::test]
async fn t_tgt_15_reviewed_action_scaling_and_sync_counts() {
    if !measure::child() {
        return;
    }
    let mut baseline = None;
    for size in [100, 1000, 10000] {
        let tmp = tempfile::tempdir().unwrap();
        let reads = scale(tmp.path(), size, 0, 0, 1).await;
        assert_eq!(reads, *baseline.get_or_insert(reads));
    }
}

#[tokio::test]
async fn streaming_journal_reads_are_constant_with_authority_and_claim_history() {
    if !measure::child() {
        return;
    }
    let mut baseline = None;
    for (history, claims, members) in [
        (0, 0, 1),
        (0, 0, 8),
        (3, 0, 1),
        (12, 0, 1),
        (0, 3, 1),
        (0, 12, 1),
        (0, 0, 32),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let reads = scale(tmp.path(), 100, history, claims, members).await;
        assert_eq!(reads, *baseline.get_or_insert(reads));
    }
}

async fn instantiate(
    owner: &mut Socket,
    target: Space,
    lock: &commonfabric_core_compiler::PlanLock,
    nonce: u8,
) -> [u8; 32] {
    use call::Value;
    use commonfabric_core_abi::space::arguments;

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
        event(target, nonce, SpaceVerbId::Instantiate, args, None),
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

struct Editor {
    server: Server,
    owner: Socket,
    target: Space,
    lock: commonfabric_core_compiler::PlanLock,
    plan: ExecutablePlan,
    hash: [u8; 32],
}

async fn install_editor(dir: &Path, source: &str) -> Editor {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    use commonfabric_core_ir::plan::decode_executable;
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

    fs::write(
        dir.join("creation.json"),
        json!({"creators":{did(&id(1)):2}}).to_string(),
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
    let lock = {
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
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap()
    };
    Editor {
        server,
        owner,
        target,
        lock,
        plan,
        hash,
    }
}

async fn burst(dir: &Path, paired: bool) {
    let Editor {
        server,
        mut owner,
        target,
        lock,
        plan,
        hash,
    } = install_editor(dir, EDITOR).await;
    let instance = instantiate(&mut owner, target, &lock, 2).await;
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
            session_values: vec![],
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
            .try_sign_cose(&large.payload(session.session_anchor, None, sha256).unwrap())
            .unwrap()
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
                            // It looks up a row through an index.
                            target: wire::Target {
                                handler: lock.exports.active["verb:entry#Board.find"],
                                ..target.clone()
                            },
                            plan_hash: hash,
                            arguments: args("Ordinary"),
                            authority: wire::Authority::Ordinary,
                            dependencies: vec![],
                            session_scope_values: vec![],
                            sealed_burst: Some(burst),
                            after_burst_id: None,
                            statement: vec![],
                        })),
                    }),
                };
                send.signature = signer
                    .try_sign_cose(&send.payload(session.session_anchor, None, sha256).unwrap())
                    .unwrap()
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

// A person types in a field and then presses a button, whose handler looks a
// row up by an index. The two events have one batch.
#[tokio::test]
async fn an_edit_and_an_event_that_uses_an_index_commit_together() {
    const NOTES: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Note { name: string; count: number }
interface State { title: Default<string,"">; notes: Default<Note[],[]> }
const edit=handler<{value:string},State>(({value},s)=>{s.title=value;});
const add=handler<{name:string},State>(({name},s)=>{s.notes.push({name,count:0});});
const count=handler<{name:string},State>(({name},s)=>{
  const found=s.notes.find((note)=>note.name===name);
  if(found) found.count=found.count+1;
});
const countTitle=handler<void,State>((_,s)=>{
  const found=s.notes.find((note)=>note.name===s.title);
  if(found) found.count=found.count+1;
});
export const Notes=pattern((s:PatternState<State>)=>({
  title:s.title,summary:s.title+": "+s.notes.map((note)=>`${note.name} ${note.count}`).join(),
  edit:edit(s),add:add(s),count:count(s),countTitle:countTitle(s),
}));
"#;
    let tmp = tempfile::tempdir().unwrap();
    let Editor {
        server,
        mut owner,
        target: space,
        lock,
        plan,
        hash,
    } = install_editor(tmp.path(), NOTES).await;
    for name in ["count", "countTitle"] {
        let verb = VerbId(lock.exports.active[&format!("verb:entry#Notes.{name}")]);
        let mut handlers = plan.handlers.values();
        let handler = handlers.find(|handler| handler.exported_verb == Some(verb));
        let seeks = commonfabric_core_exec::eval::indexed::handler_reads(&plan, handler.unwrap());
        assert_eq!(seeks.unwrap().seeks.len(), 1, "{name}");
    }
    let instance = instantiate(&mut owner, space, &lock, 2).await;
    let (browser, session) = signed_socket(&server).await;
    let summary = lock.views.active["entry#Notes.summary"];
    let space = id(10).to_vec();
    let (mut browser, _) =
        socket::subscription(browser, space, instance.to_vec(), false, summary).await;
    let text = |name: &str| arguments(&[(0, call::Value::text(&name.into()))].into()).unwrap();
    let verb = |name: &str| wire::Target {
        instance,
        handler: lock.exports.active[&format!("verb:entry#Notes.{name}")],
        owning_row: None,
    };
    let signer = key(1);
    let mut last = 1u8;
    let mut shown = vec![];
    let mut send = async |verb: wire::Target, argument, edit: Option<(wire::Target, Vec<u8>)>| {
        last += 2;
        let burst = edit.map(|(target, coalesced_argument)| {
            wire::SealedBurst::Replay(wire::ReplayBurst {
                burst_id: [last; 16],
                after_burst_id: None,
                target,
                plan_hash: hash,
                created_at_ms: now(),
                coalesced_argument,
            })
        });
        let count = 1 + usize::from(burst.is_some());
        let mut send = wire::Signed {
            request_id: 90 + u32::from(last),
            session_slot: session.session_slot,
            space: key(10).public_key().to_vec(),
            signature: vec![],
            body: wire::Body::Invoke(wire::Invocation {
                client_event_id: vec![last; 32],
                event_seq: u64::from(last),
                created_at_ms: now(),
                branch: None,
                action: wire::Action::Event(Box::new(wire::Event {
                    target: verb,
                    plan_hash: hash,
                    arguments: argument,
                    authority: wire::Authority::Ordinary,
                    dependencies: vec![],
                    session_scope_values: vec![],
                    sealed_burst: burst,
                    after_burst_id: None,
                    statement: vec![],
                })),
            }),
        };
        let payload = send.payload(session.session_anchor, None, sha256).unwrap();
        send.signature = signer.try_sign_cose(&payload).unwrap().to_vec();
        let reply = exchange(&mut browser, send.encode().unwrap()).await;
        let frame = FrameMessage::decode_batch(&reply).unwrap().0;
        assert_eq!(frame.outcomes.len(), count, "{frame:?}");
        for outcome in &frame.outcomes {
            assert!(
                matches!(outcome.kind, Outcome::Committed { .. }),
                "{frame:?}"
            );
        }
        shown = reply;
    };
    send(verb("add"), text("milk"), None).await;
    let edit = (verb("edit"), text("Shopping"));
    send(verb("count"), text("milk"), Some(edit)).await;
    // The lookup uses the title that came with the event, not the stored one.
    let edit = (verb("edit"), text("milk"));
    let nothing = arguments(&Default::default()).unwrap();
    send(verb("countTitle"), nothing, Some(edit)).await;
    let summary: Vec<_> = "milk: milk 2".encode_utf16().collect();
    let summary: Vec<_> = summary.into_iter().flat_map(u16::to_le_bytes).collect();
    assert!(shown.windows(summary.len()).any(|part| part == summary));
    drop(browser);
    server.stop().await;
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
        let (addr, control, principal, home, request): (
            SocketAddr,
            SocketAddr,
            u8,
            Vec<u8>,
            Vec<u8>,
        ) = serde_json::from_str(&config).unwrap();
        let (mut tab, welcome) = open_at(addr, principal, vec![], None).await;
        assert!(matches!(welcome, Control::Welcome { .. }));
        // Keep each Home open before the baseline so its independent space
        // and SQLite caches are outside the cost of a board viewer class.
        let reply = exchange(&mut tab, home).await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
            panic!("missing Home alias for {principal}")
        };
        assert_eq!(titles(&first.rows, false), ["Ada"]);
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
    let people = (1..=19).filter(|n| *n != 7).collect::<Vec<_>>();
    let source = BOARD
        .replace("type PerSpace,", "type PerSpace,type PerUser,")
        .replace(
            "type State={",
            r#"type State={control:PerUser<Default<string,"same">>;"#,
        )
        .replace("page:s.items", "control:s.control,page:s.items");
    let (lock, plan, _) = setup_source(dir, 10000, &people, 1, &source).await;
    let store = Store::open(installed::path(dir, 7)).unwrap();
    let instance = *store
        .reader()
        .unwrap()
        .read(|s| s.root_instance())
        .unwrap()
        .unwrap()
        .id
        .as_bytes();
    // Compare the configured Home plan and the values in each principal's partition.
    let mut homes = std::collections::BTreeMap::new();
    let mut controls = None;
    for &person in &people {
        let home = Store::open(installed::path(dir, person)).unwrap();
        let root = home.read(|s| s.root_instance()).unwrap().unwrap();
        assert_eq!(home.root_founder().unwrap(), Some(PrincipalId(id(person))));
        let bytes = home.read(|s| s.plan_bytes(root.plan)).unwrap().unwrap();
        let home_plan = commonfabric_core_ir::plan::decode_executable(&bytes).unwrap();
        let view = home_plan.views.keys().next().unwrap().0;
        homes.insert(person, subscription(id(person), *root.id.as_bytes(), view));
        let partition = u32::from_le_bytes(id(person)[..4].try_into().unwrap()).max(1);
        let mut values = vec![];
        for (&relation, def) in &plan.relations {
            if def.scope == commonfabric_core_ir::plan::Scope::PerUser {
                let key = commonfabric_core_store::schema::RelationKey {
                    lineage: plan.header.lineage,
                    relation,
                };
                for row in store
                    .read(|s| s.scan_relation(key))
                    .unwrap()
                    .into_iter()
                    .filter(|r| r.partition == partition)
                {
                    assert_eq!(row.owner, id(person));
                    values.push((relation, row.fields));
                }
            }
        }
        // Nobody wrote the control, so everyone reads its default and the
        // store holds no row of it (DATA-23).
        assert!(values.is_empty(), "{values:?}");
        let current = (root.plan, values);
        assert_eq!(&current, controls.get_or_insert_with(|| current.clone()));
    }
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
        session_values: vec![],
    })
    .encode()
    .unwrap();
    let control = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut viewers = Vec::new();
    let mut principals = std::collections::BTreeSet::new();
    for i in people {
        assert!(principals.insert(id(i)));
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(
                "CF_VIEWER",
                serde_json::to_string(&(
                    server.addr,
                    control.local_addr().unwrap(),
                    i,
                    &homes[&i],
                    &request,
                ))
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
    let classes = viewers.len() - 2;
    // These measurements overlap. Report signed deltas so releases remain visible.
    eprintln!("F42 {classes} additional classes, bytes before {before:?} after {after:?}");
    let report = |name: &str, delta: i128| {
        eprintln!(
            "F42 {name} {delta} bytes, {:.2} bytes per class",
            delta as f64 / classes as f64
        );
    };
    let arena = after.arena as i128 - before.arena as i128;
    let rust = after.rust as i128 - before.rust as i128;
    let sqlite = before
        .sqlite
        .zip(after.sqlite)
        .map(|(start, end)| i128::from(end) - i128::from(start));
    report("arena", arena);
    report("rust_live", rust);
    if let Some(delta) = sqlite {
        report("sqlite_live", delta);
    } else {
        eprintln!("F42 sqlite_live unavailable");
    }
    report("rss", after.rss as i128 - before.rss as i128);
    // Resident pages can remain mapped after a free. Check live allocations
    // independently of the arena, which can include the same bytes.
    assert_eq!(classes, 16);
    assert!(
        before.rust > 0 && after.rust > 0,
        "missing live Rust allocation samples"
    );
    let budget = classes as i128 * 64 * 1024;
    assert!(arena <= budget, "space arena grew by {arena} bytes");
    assert!(rust <= budget, "live Rust allocations grew by {rust} bytes");
    if let Some(delta) = sqlite {
        assert!(
            delta <= budget,
            "live SQLite allocations grew by {delta} bytes"
        );
    }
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
            space_key: vec![],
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
    // Checked loads evaluate the top of the diamond once more from scratch.
    let checks = usize::from(std::env::var_os("CF_CHECK_LOADS").is_some());
    assert_eq!(
        (evaluated, w.wakes.len(), w.parked_reads, w.parked_bytes),
        (1 + checks, 0, 0, 0)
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
        Some(key(99).did().clone()),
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
    let page = subscription(id(7), instance, lock.views.active["entry#default.page"]);
    let mut public = server.connect(2).await;
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut public, page).await),
        Ok(ServerMessage::First(_))
    ));
    drop(public);
    let reply = exchange(&mut viewer, request.clone()).await;
    assert!(
        matches!(ServerMessage::decode(&reply), Ok(ServerMessage::Refusal(_))),
        "{:?}",
        ServerMessage::decode(&reply)
    );
    let local = ReadDelegation::issue(
        &key(1),
        key(3).did().clone(),
        Some(key(99).did().clone()),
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
async fn separate_subscriptions_reuse_verified_providers_on_main_and_branch() -> HostResult<()> {
    if !measure::child() {
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let source = BOARD
        .replace("interface Pin {", "const Badge = pattern((s: PatternState<{}>) => ({[UI]:<span>Badge</span>})); interface Pin {")
        .replace("<strong>", "<strong><Badge/>")
        .replace("{card.title}", "{card}{card.title}");
    let (lock, _, _) = setup_source(dir, 0, &[1], 2, &source).await;
    let db = Store::open(installed::path(dir, 7))?;
    let instance = *db
        .reader()?
        .read(|s| s.root_instance())?
        .unwrap()
        .id
        .as_bytes();
    let mut members = Vec::new();
    for n in [10, 11] {
        members.push(
            *db.configured_instance(commonfabric_core_ir::plan::LineageId([n; 32]))?
                .as_bytes(),
        );
    }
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
    let ClientMessage::Subscribe(request) = ClientMessage::decode(&subscription(
        id(7),
        instance,
        lock.views.active["entry#default.[UI]"],
    ))
    .unwrap() else {
        panic!()
    };
    for (index, scope) in [None, branch, None, branch].into_iter().enumerate() {
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        measure::start();
        let reply = exchange(
            &mut tab,
            request.encode_scoped(&ReadOptions::default(), scope)?,
        )
        .await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply)? else {
            panic!()
        };
        let addresses = socket::part_rows(&first);
        for (number, member) in members.iter().enumerate() {
            assert!(addresses.contains(member), "{addresses:?}");
            let part = SubscribeMessage {
                sub_id: 2 + number as u32,
                request_id: 44 + number as u32,
                instance: member.to_vec(),
                view: 0,
                ..request.clone()
            };
            let options = ReadOptions {
                page: Some(Choice::Public),
                ..Default::default()
            };
            let bytes = exchange(&mut tab, part.encode_scoped(&options, scope)?).await;
            assert!(
                matches!(ServerMessage::decode(&bytes)?,ServerMessage::First(f) if f.sub_id==part.sub_id)
            );
        }
        let work = measure::take();
        if index >= 2 {
            assert_eq!(
                (work.plan_scans, work.plan_verifications),
                (0, 0),
                "{work:?}"
            );
        }
    }
    drop(admin);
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
    let member = db.configured_instance(commonfabric_core_ir::plan::LineageId([10; 32]))?;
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
    let check = |scope, expected: &'static str, present: bool| {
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
                present
                    == values.values().flatten().any(|edit| {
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
        check(None, "Main", true).await;
        check(
            branch,
            if scope.is_none() { "Note" } else { "Branch" },
            true,
        )
        .await;
    }
    let remove = event(
        target,
        83,
        SpaceVerbId::Remove,
        arguments(&[(1, call::Value::Bytes(member.as_bytes().to_vec()))].into()).unwrap(),
        None,
    );
    let reply = exchange(
        &mut admin,
        ClientMessage::Event(remove).encode_scoped(branch)?,
    )
    .await;
    let frame = FrameMessage::decode_batch(&reply)?.0;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    check(branch, "Branch", false).await;
    check(None, "Main", true).await;
    drop(admin);
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn sustained_reviewed_commits_keep_one_sync_per_wal() -> HostResult<()> {
    if !measure::child() {
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (lock, plan, hash) = setup_board(dir, 100, &[1]).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let journal =
        commonfabric_core_server::directory::sharded_path(&dir.join("spaces/restore"), id(7));
    use std::sync::atomic::Ordering::Relaxed;
    commonfabric_core_server::directory::measurement::INGRESS_BLOCK
        // The queue replenishes exhausted blocks. Cross two boundaries in 42 events.
        .set(16.try_into()?)
        .unwrap();
    let server = Server::start(dir, 99).await;
    let wal = journal.with_extension("entries-wal");
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, first) = socket::subscription(
        browser,
        id(7).to_vec(),
        instance.to_vec(),
        false,
        lock.views.active["entry#default.[UI]"],
    )
    .await;
    for nonce in 256..=297 {
        let bytes = reviewed(&first, &session, instance, &plan, hash.0, nonce, None);
        measure::start();
        let reply = exchange(&mut browser, bytes).await;
        let w = measure::take();
        let frame = FrameMessage::decode_batch(&reply)?.0;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
        if nonce == 256 {
            // Cross multiple checkpoint and reservation boundaries on the same socket.
            let log = rusqlite::Connection::open(journal.with_extension("entries"))?;
            let page_size: i64 = log.pragma_query_value(None, "page_size", |r| r.get(0))?;
            log.execute_batch(&format!(
                "CREATE TABLE padding(data BLOB);
               CREATE TRIGGER grow AFTER INSERT ON retries BEGIN
               INSERT INTO padding VALUES(zeroblob({})); END;",
                page_size * 110
            ))?;
        } else {
            assert_eq!(
                (w.syncs, w.journal, w.other_syncs),
                (1, 1, 0),
                "nonce {nonce} {w:?}"
            );
        }
    }
    let frames = measure::FRAMES.load(Relaxed);
    assert!(frames > 3000, "only {frames} frames maintained");
    assert!(measure::REFILLS.load(Relaxed) >= 2);
    assert!(measure::MAINTENANCE_SYNCS.load(Relaxed) > 0);
    assert!(fs::metadata(&wal)?.len() < 4096 * 4096);
    drop(browser);
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn reviewed_handler_refusal_retains_the_signed_render_slice_after_trim() -> HostResult<()> {
    let source = BOARD.replace(
        "s.saved=detail.value;",
        r#"if(detail.value==="committed") throw new Error("Declined"); s.saved=detail.value;"#,
    );
    reviewed_after_edit(&source, ReviewEdit::Change).await
}

#[tokio::test]
async fn reviewed_slice_when_change_is_first_retained_batch() -> HostResult<()> {
    reviewed_after_edit(BOARD, ReviewEdit::Trim).await
}

fn reviewed_file_board(files: &str) -> String {
    BOARD
        .replace("UI,myRole", "UI,myRole,searchText")
        .replace("{file:BlobRef}[]", "{file:BlobRef,name:string}[]")
        .replace("s.files.push({file})", r#"s.files.push({file,name:"Room"})"#)
        .replace(r#"Pick<State,"title">>(({value},s)=>{s.title=value;"#, r#"Pick<State,"files">>(({value},s)=>{const row=s.files.find(r=>r.name===value); if(row!==undefined)s.files.remove(row);"#)
        .replace("<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[s.title]} oncf-submit={send(s)}/>", "")
        .replace(r#"s.files.map(item=><img src={item.file} alt="file"/>)"#, files)
}

#[tokio::test]
async fn reviewed_slice_after_owner_deletion() -> HostResult<()> {
    let source = reviewed_file_board(
        r#"s.files.map(item=><div><img src={item.file} alt="file"/>{item.name}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send" discloses={[item.name]} oncf-submit={send(s)}/></div>)"#,
    );
    reviewed_after_edit(&source, ReviewEdit::Delete).await
}

#[tokio::test]
async fn reviewed_slice_after_search_result_deletion() -> HostResult<()> {
    let source = reviewed_file_board(
        r#"searchText(s.files,"Room",{fields:r=>[r.name]}).map(hit=>{
            const name=hit.row.name;
            return <div><img src={hit.row.file} alt="file"/>{name}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send" discloses={[name]} oncf-submit={send(s)}/></div>;
        })"#,
    );
    reviewed_after_edit(&source, ReviewEdit::Delete).await
}

#[tokio::test]
async fn reviewed_slice_after_space_member_departure() -> HostResult<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let source = BOARD
        .replace("UI,myRole", "UI,myRole,members")
        .replace(
            "State>)=>({\n retitle:",
            r#"State>)=>{
 const status = members().length > 1 ? "Shared" : "Solo";
 return { retitle:"#,
        )
        .replace(
            "{s.title}<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[s.title]}",
            "{status}<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[status]}",
        )
        .replace(" </div>\n}));", " </div>\n};});");
    let (lock, plan, hash) = setup_source(dir, 100, &[1, 2], 1, &source).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let db = Store::open(installed::path(dir, 7))?;
    let space = *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes();
    db.park()?;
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
    let stale = reviewed(&first, &session, instance, &plan, hash.0, 79, None);
    let mut peer = server.connect(2).await;
    commit(&mut peer, (id(7), space), 55, SpaceVerb::Leave).await;
    let frame = FrameMessage::decode_batch(&receive(&mut browser).await)?.0;
    assert_eq!(titles(&frame.deltas[0].delta, true), ["Solo"]);
    browser.send(Message::Binary(stale.into())).await?;
    let outcome = socket::outcome(&mut browser, &[79; 32]).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == call::ReasonClass::Evidence),
        "{outcome:?}"
    );
    drop((browser, peer));
    server.stop().await;
    assert_original_disclosure(dir, 7, 79, 0, b"Shared")
}

#[tokio::test]
async fn reviewed_slice_after_same_space_role_change() -> HostResult<()> {
    use commonfabric_core_protocol::argument::{Argument, encode_arguments};
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let source = r#"
import {pattern,handler,UI,myRole,type Default,type InstanceRef,type PatternState,
 type TrustedActionWrite} from "@commonfabric/pattern-language";
type Entry={piece:InstanceRef<{title:string}>};
type State={entries:Default<Entry[],[]>;saved:TrustedActionWrite<Default<string,"">,typeof send,"Send","Room">};
const append=handler<Entry,Pick<State,"entries">>(({piece},s)=>{s.entries.push({piece});});
const send=handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
export const Board=pattern((s:PatternState<State>)=>({
 title:"Board",append:append(s),send:send(s),saved:s.saved,
 [UI]:<div>{s.entries.map(row=>{
   const viewer=myRole(row.piece);
   const role=viewer==="owner"?"Owner":viewer==="writer"?"Writer":"Other";
   return <span>{role}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send" discloses={[role]} oncf-submit={send(s)}/></span>;
 })}</div>
}));
"#;
    let Editor {
        server,
        mut owner,
        target,
        lock,
        plan,
        hash,
    } = install_editor(dir, source).await;
    let instance = instantiate(&mut owner, target, &lock, 2).await;
    let piece = instantiate(&mut owner, target, &lock, 3).await;
    let args = encode_arguments(&[(0, Argument::Handle(piece))].into()).unwrap();
    let mut append = event((target.0, instance), 4, SpaceVerbId::Leave, args, None);
    append.handler = lock.exports.active["verb:entry#Board.append"];
    append.plan = Some(hash);
    let frame = invoke(&mut owner, append).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(2), core::Role::Owner),
    )
    .await;
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, first) = socket::subscription(
        browser,
        target.0.to_vec(),
        instance.to_vec(),
        false,
        lock.views.active["entry#Board.[UI]"],
    )
    .await;
    assert_eq!(titles(&first.rows, false), ["Owner"]);
    let stale = reviewed(&first, &session, instance, &plan, hash, 79, None);
    commit(
        &mut owner,
        target,
        6,
        SpaceVerb::Grant(person(1), core::Role::Writer),
    )
    .await;
    let frame = FrameMessage::decode_batch(&receive(&mut browser).await)?.0;
    assert_eq!(titles(&frame.deltas[0].delta, true), ["Writer"]);
    browser.send(Message::Binary(stale.into())).await?;
    let outcome = socket::outcome(&mut browser, &[79; 32]).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == call::ReasonClass::Evidence),
        "{outcome:?}"
    );
    drop((browser, owner));
    server.stop().await;
    assert_original_disclosure(dir, 10, 79, 0, b"Owner")
}

#[tokio::test]
async fn reviewed_slice_after_configured_member_rename() -> HostResult<()> {
    let source = BOARD
        .replace("<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[s.title]} oncf-submit={send(s)}/>", "")
        .replace("card=><span>{card.title}</span>", "card=>{const title=card.title; return <span>{title}<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[title]} oncf-submit={send(s)}/></span>;}");
    reviewed_after_edit(&source, ReviewEdit::Rename).await
}

#[tokio::test]
async fn reviewed_slice_after_configured_text_provider_removal() -> HostResult<()> {
    use commonfabric_core_ir::plan::LineageId;
    let source = BOARD
        .replace("type BlobRef", "type BlobRef,type Text")
        .replace("interface Pin {", r#"interface Pin { body:Default<Text,"Note">;"#)
        .replace(r#"title: "Note""#, "title: s.body")
        .replace(r#"title: "Poll""#, "title: s.body")
        .replace("interface Card { title: string", "interface Card { title: Text")
        .replace("s.cardTitle=value;", r#"s.cardTitle="packed";"#)
        .replace("<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[s.title]} oncf-submit={send(s)}/>", "")
        .replace("card=><span>{card.title}</span>", "card=>{const title=card.title; return <span>{title}<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[title]} oncf-submit={send(s)}/></span>;}");
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (lock, plan, hash) = setup_source(dir, 100, &[1], 1, &source).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let db = Store::open(installed::path(dir, 7))?;
    let member = db.configured_instance(LineageId([10; 32]))?;
    let target = (
        id(7),
        *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes(),
    );
    db.park()?;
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
    let stale = reviewed(&first, &session, instance, &plan, hash.0, 79, None);
    let mut admin = server.connect(1).await;
    let remove = event(
        target,
        78,
        SpaceVerbId::Remove,
        arguments(&[(1, call::Value::Bytes(member.as_bytes().to_vec()))].into()).unwrap(),
        None,
    );
    let frame = invoke(&mut admin, remove).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    let update = FrameMessage::decode_batch(&receive(&mut browser).await)?.0;
    assert!(update.outcomes.is_empty());
    browser.send(Message::Binary(stale.into())).await?;
    let outcome = socket::outcome(&mut browser, &[79; 32]).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == call::ReasonClass::Evidence),
        "{outcome:?}"
    );
    drop((browser, admin));
    server.stop().await;
    assert_original_disclosure(dir, 7, 79, 0, b"Note")
}

#[tokio::test]
async fn base_only_session_rejects_signed_invocation_after_compact_withdrawal() -> HostResult<()> {
    use commonfabric_core_server::lifecycle::{D52_COMPACT, Features};
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (lock, plan, hash) = setup_board(dir, 0, &[1]).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let server = Server::start(dir, 99).await;
    let (mut tab, reply, anchor) =
        open_with_anchor(server.addr, 1, vec![], None, vec![], vec!["base".into()]).await;
    assert!(matches!(reply, Control::Welcome { .. }));
    let mut features = Features::default();
    features.offers.retain(|f| f != D52_COMPACT);
    server.sessions.set_features(features);
    assert_eq!(server.sessions.active(), 1);

    let mut signed = wire::Signed {
        request_id: 1,
        session_slot: 0,
        space: key(7).public_key().to_vec(),
        signature: vec![],
        body: wire::Body::Invoke(
            wire::ReplayBurst {
                burst_id: [7; 16],
                after_burst_id: None,
                target: wire::Target {
                    instance,
                    handler: lock.exports.active["verb:entry#default.edit"],
                    owning_row: None,
                },
                plan_hash: hash.0,
                created_at_ms: now(),
                coalesced_argument: arguments(&[(0, call::Value::text(&"Changed".into()))].into())
                    .unwrap(),
            }
            .recover(1),
        ),
    };
    signed.signature = key(1)
        .try_sign_cose(&signed.payload(anchor, None, sha256).unwrap())
        .unwrap()
        .to_vec();
    let closing = exchange(&mut tab, signed.encode().unwrap()).await;
    assert_eq!(closing[5], 19);
    assert_eq!(closing.last(), Some(&4));
    drop(tab);
    server.stop().await;
    Ok(())
}

async fn fork_at(admin: &mut Socket, target: Space, position: u64) -> HostResult<u64> {
    let fork = event(
        target,
        80,
        SpaceVerbId::Branch,
        arguments(&[(1, call::Value::Bytes(position.to_le_bytes().to_vec()))].into()).unwrap(),
        None,
    );
    let frame = invoke(admin, fork).await;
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
    Ok(u64::from_le_bytes(bytes.as_slice().try_into()?))
}

async fn remove_provider(author: &mut Socket, target: Space, member: [u8; 32]) {
    let remove = event(
        target,
        88,
        SpaceVerbId::Remove,
        arguments(&[(1, call::Value::Bytes(member.to_vec()))].into()).unwrap(),
        None,
    );
    let reply = invoke(author, remove).await;
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
}

async fn edit_provider(author: &mut Socket, member: [u8; 32], toggle: u32, nonce: u8) {
    let mut edit = event(
        (id(7), member),
        nonce,
        SpaceVerbId::Branch,
        arguments(&Default::default()).unwrap(),
        None,
    );
    edit.handler = toggle;
    let reply = invoke(author, edit).await;
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
}

fn text_ordered_board() -> String {
    BOARD
        .replace("type BlobRef", "type BlobRef,type Text")
        .replace(
            "interface Pin {",
            r#"interface Pin { body:Default<Text,"Zulu">;"#,
        )
        .replace(r#"title: "Note""#, "title: s.body")
        .replace(r#"title: "Poll""#, "title: s.body")
        .replace("s.pinned = !s.pinned;", r#"s.body = "Aardvark";"#)
        .replace(
            "interface Card { title: string",
            "interface Card { title: Text",
        )
}

#[tokio::test]
async fn space_engine_skips_removed_providers_in_a_fresh_window() -> HostResult<()> {
    use commonfabric_core_ir::{
        identity::Id,
        plan::{FieldId, LineageId},
    };
    use commonfabric_core_store::{
        instances::{InterfaceCell, InterfaceRow, Labeled},
        schema::{Value, key::Kind},
    };
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    // Keep the configured consumer on the engine route, with no reviewed
    // writes, uploads or role reads.
    let mut source = BOARD.split_once("type State=").unwrap().0.to_owned();
    source.push_str(
        r#"
export default pattern((s:PatternState<{cards:Members<Card>}>)=>({
 [UI]:<div>{s.cards.slice(0,1).map(card=><span>{card.title}</span>)}</div>
}));
"#,
    );
    let (lock, plan, _) = board::seed_members(dir, 7, &source, &[1], 2);
    fs::write(dir.join("creation.json"), "{}")?;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let mut db = Store::open(installed::path(dir, 7))?;
    let space = *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes();
    let contract = plan.interface.requires.first_key_value().unwrap().1;
    let field = contract.outputs.first_key_value().unwrap().0.0;
    for (n, title) in [(10, "Alpha"), (11, "Zulu")] {
        let lineage = LineageId([n; 32]);
        let member = db.configured_instance(lineage)?;
        let row = InterfaceRow {
            instance: *member.as_bytes(),
            plan: db.active_plan(lineage)?.unwrap().0,
            existence: 0,
            allow_skip: false,
            fields: [(
                field,
                InterfaceCell::Value(Labeled {
                    value: Value::text(&title.into()),
                    label: 0,
                }),
            )]
            .into(),
        };
        db.write(|w| {
            w.put_interface(
                Id::from_bytes([8; 32]),
                member,
                &row,
                &[(FieldId(field), Kind::Text)].into(),
                &[],
            )
        })?;
    }
    let removed = *db.configured_instance(LineageId([10; 32]))?.as_bytes();
    db.park()?;
    let server = Server::start(dir, 99).await;
    let first_titles = async || {
        let (_reader, first) = socket::subscription(
            socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await,
            id(7).to_vec(),
            instance.to_vec(),
            false,
            lock.views.active["entry#default.[UI]"],
        )
        .await;
        titles(&first.rows, false)
    };
    assert_eq!(first_titles().await, ["Alpha"]);
    let mut admin = server.connect(1).await;
    remove_provider(&mut admin, (id(7), space), removed).await;
    assert_eq!(first_titles().await, ["Zulu"]);
    drop(admin);
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn configured_text_reorders_the_consumer_after_a_direct_provider_edit() -> HostResult<()> {
    use commonfabric_core_ir::plan::{LineageId, decode_executable};
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut source = text_ordered_board();
    let start = source.find("[UI]:<div>{s.title}").unwrap();
    source.replace_range(
        start..,
        "[UI]:<div>{s.cards.slice(0,1).map(card=><span>{card.title}</span>)}</div>}));",
    );
    let (lock, plan, _) = setup_source(dir, 0, &[1], 2, &source).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let db = Store::open(installed::path(dir, 7))?;
    let member = *db.configured_instance(LineageId([10; 32]))?.as_bytes();
    let space = *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes();
    db.park()?;
    let provider = decode_executable(&fs::read(dir.join("note.plan"))?).unwrap();
    let toggle = provider.interface.verbs.keys().next().unwrap().0;
    let server = Server::start(dir, 99).await;
    let (mut reader, first) = socket::subscription(
        socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await,
        id(7).to_vec(),
        instance.to_vec(),
        false,
        lock.views.active["entry#default.[UI]"],
    )
    .await;
    assert_eq!(titles(&first.rows, false), ["Alpha"]);
    let mut author = server.connect(1).await;
    edit_provider(&mut author, member, toggle, 87).await;
    let frame = FrameMessage::decode_batch(&receive(&mut reader).await)?.0;
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(titles(&frame.deltas[0].delta, true), ["Aardvark"]);

    // This view reads no roles. Removing its first provider must still
    // advance the window to the next live title.
    remove_provider(&mut author, (id(7), space), member).await;
    let frame = FrameMessage::decode_batch(&receive(&mut reader).await)?.0;
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(titles(&frame.deltas[0].delta, true), ["Alpha"]);

    drop((author, reader));
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn configured_text_order_keeps_the_provider_removed_on_main_after_the_fork() -> HostResult<()>
{
    use commonfabric_core_ir::plan::LineageId;
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let source = text_ordered_board().replace("s.cards.map", "s.cards.slice(0,1).map");
    let (lock, plan, _) = setup_source(dir, 0, &[1], 2, &source).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let db = Store::open(installed::path(dir, 7))?;
    let member = *db.configured_instance(LineageId([11; 32]))?.as_bytes();
    let space = *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes();
    let position = db.reader()?.read(|s| Ok(s.image_positions()?.batch))?;
    db.park()?;
    let server = Server::start(dir, 99).await;
    let mut author = server.connect(1).await;
    let branch = fork_at(&mut author, (id(7), space), position).await?;
    remove_provider(&mut author, (id(7), space), member).await;
    let request = ClientMessage::decode(&subscription(
        id(7),
        instance,
        lock.views.active["entry#default.[UI]"],
    ))?;
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let reply = exchange(&mut tab, request.encode_scoped(Some(branch))?).await;
    let ServerMessage::First(first) = ServerMessage::decode(&reply)? else {
        panic!(
            "Expected the fork to retain its provider, got {:?}",
            ServerMessage::decode(&reply)
        )
    };
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    use commonfabric_core_store::schema::Value;
    let changes = decode_projection(&first.rows, false).unwrap();
    let titles = changes
        .values()
        .flatten()
        .filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields),
            _ => None,
        })
        .flat_map(|fields| fields.values().flatten())
        .filter_map(|field| match &field.value {
            Some(Value::Text(text)) if text == b"Alpha" || text == b"Zulu" => Some(text.as_slice()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(titles, [b"Alpha"]);
    drop((author, tab));
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn configured_text_review_reconstructs_the_window_after_removal() -> HostResult<()> {
    use commonfabric_core_ir::plan::{LineageId, decode_executable};
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let source = text_ordered_board()
        .replace("<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[s.title]} oncf-submit={send(s)}/>", "")
        .replace("s.cards.map(card=><span>{card.title}</span>)", "s.cards.slice(0,1).map(card=>{const title=card.title; return <span>{title}<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Send\" discloses={[title]} oncf-submit={send(s)}/></span>;})");
    let (lock, plan, hash) = setup_source(dir, 100, &[1], 2, &source).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let db = Store::open(installed::path(dir, 7))?;
    let first = *db.configured_instance(LineageId([10; 32]))?.as_bytes();
    let alpha = *db.configured_instance(LineageId([11; 32]))?.as_bytes();
    let space = *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes();
    db.park()?;
    let provider = decode_executable(&fs::read(dir.join("note.plan"))?).unwrap();
    let toggle = provider.interface.verbs.keys().next().unwrap().0;
    let server = Server::start(dir, 99).await;
    let mut admin = server.connect(1).await;
    edit_provider(&mut admin, first, toggle, 87).await;
    remove_provider(&mut admin, (id(7), space), first).await;
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, shown) = socket::subscription(
        browser,
        id(7).to_vec(),
        instance.to_vec(),
        false,
        lock.views.active["entry#default.[UI]"],
    )
    .await;
    let stale = reviewed_with_card(
        (&shown, "Alpha"),
        &session,
        instance,
        &plan,
        hash.0,
        79,
        None,
    );
    edit_provider(&mut admin, alpha, toggle, 89).await;
    let frame = FrameMessage::decode_batch(&receive(&mut browser).await)?.0;
    assert_eq!(titles(&frame.deltas[0].delta, true), ["Aardvark"]);
    browser.send(Message::Binary(stale.into())).await?;
    let outcome = socket::outcome(&mut browser, &[79; 32]).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == call::ReasonClass::Evidence),
        "{outcome:?}"
    );
    drop((browser, admin));
    server.stop().await;
    assert_original_disclosure(dir, 7, 79, 0, b"Alpha")
}

#[tokio::test]
async fn compact_server_refuses_binary_d52_client_at_open() {
    let tmp = tempfile::tempdir().unwrap();
    let server = Server::start(tmp.path(), 99).await;
    let (socket, reply) = open_features(
        server.addr,
        1,
        vec![],
        None,
        vec![],
        vec!["base".into(), "d52".into()],
    )
    .await;
    drop(socket);
    server.stop().await;
    let Control::Refused {
        reason, features, ..
    } = reply
    else {
        panic!("Expected a feature refusal");
    };
    assert_eq!(
        reason,
        commonfabric_core_abi::session::Refused::UpdateRequired
    );
    assert_eq!(features, ["d52-compact"]);
}

enum ReviewEdit {
    Rename,
    Change,
    Trim,
    Delete,
}

async fn reviewed_after_edit(source: &str, change: ReviewEdit) -> HostResult<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (lock, plan, hash) = setup_source(dir, 100, &[1], 1, source).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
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
    if matches!(change, ReviewEdit::Change) {
        let signed = reviewed(&first, &session, instance, &plan, hash.0, 77, None);
        let frame = FrameMessage::decode_batch(&exchange(&mut browser, signed).await)?.0;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Refused { .. }),
            "{frame:?}"
        );
    }
    let stale = reviewed(&first, &session, instance, &plan, hash.0, 79, None);
    let (verb, value, original) = match change {
        ReviewEdit::Rename => ("verb:entry#default.rename", "Main", b"Note"),
        ReviewEdit::Delete => ("verb:entry#default.edit", "Room", b"Room"),
        ReviewEdit::Change | ReviewEdit::Trim => ("verb:entry#default.edit", "Changed", b"Room"),
    };
    // Commit a separate edit before submitting the signed review.
    let mut setter = Setter::new(
        session.clone(),
        key(7).public_key(),
        wire::Target {
            instance,
            handler: lock.exports.active[verb],
            owning_row: None,
        },
        hash.0,
    )
    .unwrap();
    let edit = setter
        .edit(
            &key(1),
            now(),
            [6; 16],
            2,
            78,
            arguments(&[(0, call::Value::text(&value.into()))].into()).unwrap(),
        )
        .unwrap();
    let frame = FrameMessage::decode_batch(&exchange(&mut browser, edit[0].clone()).await)?.0;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    if matches!(change, ReviewEdit::Trim) {
        // Model the retained log while the browser still holds the delivery.
        let mut db = rusqlite::Connection::open(installed::path(dir, 7))?;
        let tx = db.transaction()?;
        let batch: u64 = tx.query_row("SELECT max(batch) FROM batch_log", [], |r| r.get(0))?;
        tx.execute("DELETE FROM batch_log WHERE batch < ?", [batch])?;
        tx.execute(
            "INSERT OR REPLACE INTO meta VALUES('history_floor',?)",
            [batch.to_le_bytes()],
        )?;
        tx.commit()?;
    }
    let reply = exchange(&mut browser, stale).await;
    let frame = FrameMessage::decode_batch(&reply)
        .unwrap_or_else(|e| {
            panic!(
                "{e:?} {:?} {:?}",
                Control::decode(&reply),
                wire::Failure::decode(&reply)
            )
        })
        .0;
    assert!(
        matches!(&frame.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == call::ReasonClass::Evidence),
        "{frame:?}"
    );
    drop(browser);
    server.stop().await;
    if matches!(change, ReviewEdit::Change) {
        assert_original_disclosure(dir, 7, 77, 0, b"Room")?;
    }
    assert_original_disclosure(dir, 7, 79, 0, original)
}

fn assert_review_snapshot(payload: &[u8], slice: &[u8]) {
    // These controls disclose a title and no space acts. The three digests
    // end the signed review.
    let digests = payload.last_chunk::<96>().unwrap();
    assert_eq!(sha256(slice), digests[..32]);
}

fn assert_original_disclosure(
    dir: &Path,
    space: u8,
    nonce: u8,
    index: usize,
    title: &[u8],
) -> HostResult<()> {
    use commonfabric_core_store::log::{read_batch, trim_batch_log};
    let file = installed::path(dir, space);
    let batch: u64 = rusqlite::Connection::open(&file)?.query_row(
        "SELECT batch FROM events WHERE retry_key=?",
        [[nonce; 32]],
        |r| r.get(0),
    )?;
    let mut store = Store::open(&file)?;
    while trim_batch_log(&mut store, batch)? < batch {}
    let record = store
        .read(|s| read_batch(s, s.image_positions()?.generation, batch))?
        .unwrap();
    let evidence = record.events[index]
        .evidence
        .as_ref()
        .unwrap()
        .strip_prefix(b"CFRE\x01")
        .unwrap();
    let (payload, slice) =
        evidence[4..].split_at(u32::from_le_bytes(evidence[..4].try_into()?) as usize);
    assert_review_snapshot(payload, slice);
    assert!(slice.windows(title.len()).any(|w| w == title));
    assert!(slice.ends_with(&record.events[index].plan_hash));
    store.park()?;
    Ok(())
}

#[tokio::test]
async fn reviewed_slice_survives_history_trim_and_missing_claim_blocks_recovery() -> HostResult<()>
{
    use commonfabric_core_server::directory::Directory;
    use commonfabric_core_store::log::{read_batch, trim_batch_log};
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (lock, plan, hash) = setup_board(dir, 100, &[1]).await;
    let instance = installed::root(dir, 7, &key(1), &plan);
    let file = installed::path(dir, 7);
    let backup = dir.join("backup.sqlite");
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
    for nonce in [76, 250] {
        if nonce == 250 {
            rusqlite::Connection::open(&file)?
                .execute("VACUUM INTO ?", [backup.to_str().unwrap()])?;
        }
        let bytes = reviewed(&first, &session, instance, &plan, hash.0, nonce, None);
        let frame = FrameMessage::decode_batch(&exchange(&mut browser, bytes).await)?.0;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
    }
    drop(browser);
    server.stop().await;
    let db = rusqlite::Connection::open(&file)?;
    let (batch, raw): (u64, Vec<u8>) = db.query_row(
        "SELECT batch,record FROM events JOIN batch_log USING(batch) WHERE retry_key=?",
        [[250u8; 32]],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert!(raw.len() < 8192, "{} inline bytes", raw.len());
    let stored: (usize, usize) = db.query_row(
        "SELECT count(*),sum(length(bytes)) FROM blobs WHERE instr(bytes,?)>0",
        [b"large reviewed input".as_slice()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(stored, (1, "large reviewed input ".len() * 1024));
    assert!(!raw.windows(20).any(|w| w == b"large reviewed input"));
    drop(db);
    let mut store = Store::open(&file)?;
    while trim_batch_log(&mut store, batch)? < batch {}
    let (event, public) = store.read(|s| {
        let record = read_batch(s, s.image_positions()?.generation, batch)?.unwrap();
        let event = record.events.into_iter().next().unwrap();
        let public = commonfabric_core_store::signers::by_id(s, event.signer_id.unwrap())?.unwrap();
        Ok((event, public))
    })?;
    assert!(event.arguments[0].value.len() > 30000);
    let replay_path = dir.join("replay.sqlite");
    fs::copy(&backup, &replay_path)?;
    let mut replay = Store::open(&replay_path)?;
    store.read(|s| {
        use commonfabric_core_store::{
            log::PriorRowState,
            sequencer::{EventOverlay, Sequencer},
        };
        let generation = s.image_positions()?.generation;
        let record = read_batch(s, generation, batch)?.unwrap();
        let change = &record.prior_rows[0];
        let PriorRowState::Existed(prior) = &change.prior else {
            panic!()
        };
        let field = *prior.changed_fields.first_key_value().unwrap().0;
        let mut ran = false;
        Sequencer::open(&mut replay, Default::default())?.replay_batch(
            s,
            generation,
            batch,
            &mut |_, input, view| {
                ran = true;
                assert_eq!(input.evidence, event.evidence);
                let args = commonfabric_core_abi::space::read_arguments(&input.arguments[0].value)
                    .unwrap();
                let call::Value::Record(detail) = &args[&0] else {
                    panic!()
                };
                let mut row = view.get(change.relation, &change.id)?.unwrap();
                row.fields.insert(field, detail[&0].clone());
                let mut overlay = EventOverlay::new(event.outcome.clone());
                overlay.upserts.push((change.relation, row));
                Ok(overlay)
            },
            Default::default(),
        )?;
        assert!(ran);
        assert_eq!(
            replay.read(|s| read_batch(s, generation, batch))?,
            Some(record)
        );
        Ok(())
    })?;
    replay.park()?;
    let bytes = event.evidence.unwrap();
    let bytes = bytes.strip_prefix(b"CFRE\x01").unwrap();
    let (payload, slice) = bytes[4..].split_at(u32::from_le_bytes(bytes[..4].try_into()?) as usize);
    commonfabric_core_identity::verify_indexed(
        &public,
        session.session_slot,
        session.session_slot,
        payload,
        event.signature.unwrap().signature().unwrap(),
    )?;
    assert_review_snapshot(payload, slice);
    assert!(payload.windows(6).any(|w| w == br"\u006c"));
    assert!(slice.windows(4).any(|w| w == b"Room"));
    assert!(slice.ends_with(&hash.0));
    store.park()?;
    let root = dir.join("spaces");
    let journal = commonfabric_core_server::directory::sharded_path(&root.join("restore"), id(7));
    let log = rusqlite::Connection::open(journal.with_extension("entries"))?;
    assert_eq!(log.execute("DELETE FROM plane WHERE kind='grants' AND id=(SELECT max(id) FROM plane WHERE kind='grants')",[])?,1);
    assert_eq!(
        log.query_row(
            "SELECT count(*) FROM retries WHERE retry_key=?",
            [[250u8; 32]],
            |r| r.get::<_, usize>(0)
        )?,
        1
    );
    drop(log);
    assert_eq!(
        Directory::restore_backup(&root, id(7), &backup, false)
            .unwrap_err()
            .to_string(),
        "Stale restore journal"
    );
    Directory::restore_backup(&root, id(7), &backup, true)?;
    Ok(())
}

#[tokio::test]
async fn configured_text_and_public_siblings_survive_private_columns_on_both_images()
-> HostResult<()> {
    use commonfabric_core_ir::{
        identity::Id,
        plan::{FieldId, LineageId},
    };
    use commonfabric_core_store::{
        instances::{InterfaceCell, InterfaceRow, Labeled},
        labels::LabelStore,
        schema::{Value, key::Kind},
    };
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let source = BOARD
        .replace("type BlobRef", "type BlobRef,type Text")
        .replace(
            "interface Pin {",
            r#"interface Pin { body:Default<Text,"draft">;"#,
        )
        .replace(
            "toggle: toggle(s),",
            r#"toggle: toggle(s), body:s.body, secret:"private","#,
        )
        .replace(
            "interface Card {",
            "interface Card { secret:string; body:Text;",
        )
        .replace("{card.title}", "{card.title}{card.body}")
        .replace(
            "page:s.items",
            r#"filtered:s.cards.filter(c=>c.secret==="withheld").map(c=>c.title),page:s.items"#,
        );
    let (lock, plan, _) = setup_source(dir, 0, &[1], 1, &source).await;
    let mut db = Store::open(installed::path(dir, 7))?;
    let instance = *db.read(|s| s.root_instance())?.unwrap().id.as_bytes();
    let member = db.configured_instance(LineageId([10; 32]))?;
    let class = LabelStore::open(&db)?.intern_labels(
        &mut db,
        &[commonfabric_core_kernel::Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(did(&id(3)))]],
            ..Default::default()
        }],
    )?[0];
    let contract = plan
        .interface
        .requires
        .values()
        .find(|c| c.outputs.len() == 3)
        .unwrap();
    let mut row = InterfaceRow {
        instance: *member.as_bytes(),
        plan: db.active_plan(LineageId([10; 32]))?.unwrap().0,
        existence: 0,
        allow_skip: false,
        fields: Default::default(),
    };
    let mut kinds = std::collections::BTreeMap::new();
    for (&field, def) in &contract.outputs {
        let (value, label) = match def.name.current.index_key() {
            b"title" => ("public title", 0),
            b"body" => ("stale body", 0),
            b"secret" => ("withheld", class),
            _ => panic!(),
        };
        kinds.insert(FieldId(field.0), Kind::Text);
        row.fields.insert(
            field.0,
            InterfaceCell::Value(Labeled {
                value: Value::text(&value.into()),
                label,
            }),
        );
    }
    db.write(|w| w.put_interface(Id::from_bytes([8; 32]), member, &row, &kinds, &[]))?;
    let target = (
        id(7),
        *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes(),
    );
    let position = db.reader()?.read(|s| Ok(s.image_positions()?.batch))?;
    db.park()?;
    let server = Server::start(dir, 99).await;
    let mut admin = server.connect(1).await;
    let branch = Some(fork_at(&mut admin, target, position).await?);

    for scope in [None, branch] {
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let request = ClientMessage::decode(&subscription(
            id(7),
            instance,
            lock.views.active["entry#default.[UI]"],
        ))
        .unwrap();
        let reply = exchange(&mut tab, request.encode_scoped(scope)?).await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply)? else {
            panic!("scope {scope:?} {:?}", ServerMessage::decode(&reply))
        };
        let values =
            commonfabric_core_protocol::payload::decode_projection(&first.rows, false).unwrap();
        let includes = |v: &str| {
            values.values().flatten().any(|edit| {
                let commonfabric_core_protocol::payload::Edit::Update { fields, .. } = edit else {
                    return false;
                };
                fields
                    .values()
                    .flatten()
                    .any(|f| f.value == Some(Value::text(&v.into())))
            })
        };
        assert!(
            includes("public title") && includes("draft"),
            "{scope:?} {values:?}"
        );
        assert!(!includes("withheld") && !includes("stale body"));
        let predicate = ClientMessage::decode(&subscription(
            id(7),
            instance,
            lock.views.active["entry#default.filtered"],
        ))?;
        let reply = exchange(&mut tab, predicate.encode_scoped(scope)?).await;
        assert!(
            matches!(ServerMessage::decode(&reply)?, ServerMessage::Refusal(_)),
            "private predicate in {scope:?}"
        );
        if scope.is_none() {
            remove_provider(&mut admin, target, *member.as_bytes()).await;
            let (frame, ended) = FrameMessage::decode_batch(&receive(&mut tab).await)?;
            assert!(ended.is_empty(), "{ended:?}");
            assert_eq!(frame.deltas.len(), 1);
            assert_eq!(frame.deltas[0].sub_id, first.sub_id);
            use commonfabric_core_protocol::payload::{Edit, decode_projection};
            let edits = decode_projection(&frame.deltas[0].delta, true).unwrap();
            assert!(
                edits
                    .values()
                    .flatten()
                    .any(|e| matches!(e, Edit::Remove(_))),
                "{edits:?}"
            );
        }
    }
    drop(admin);
    server.stop().await;
    Ok(())
}

#[tokio::test]
async fn live_text_order_requires_access_on_main_and_branch() -> HostResult<()> {
    use commonfabric_core_ir::{
        identity::Id,
        plan::{FieldId, LineageId},
    };
    use commonfabric_core_store::{
        instances::{InterfaceCell, InterfaceRow, Labeled},
        labels::LabelStore,
        schema::{Value, key::Kind},
    };
    if !measure::child() {
        return Ok(());
    }
    let mut baseline = None;
    for (hidden, versions) in [(false, 0), (false, 10_000), (true, 0)] {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let source = BOARD
            .replace("type BlobRef", "type BlobRef,type Text")
            .replace(
                "interface Pin {",
                r#"const Badge = pattern((s: PatternState<{}>) => ({[UI]:<span>Badge</span>}));
            interface Pin { body:Default<Text,"Zulu">;"#,
            )
            .replace("<strong>", "<strong><Badge/>")
            .replace(r#"title: "Note","#, r#"title:s.body,name:"note","#)
            .replace(r#"title: "Poll","#, r#"title:s.body,name:"poll","#)
            .replace(
                "interface Card { title: string;",
                "interface Card { title:Text; name:string;",
            )
            .replace(
                "s.cards.map(card=><span>{card.title}",
                "s.cards.slice(0,1).map(card=><span>{card.name}",
            );
        let (lock, plan, _) = setup_source(dir, 0, &[1], 2, &source).await;
        let mut db = Store::open(installed::path(dir, 7))?;
        let instance = *db.read(|s| s.root_instance())?.unwrap().id.as_bytes();
        let private = LabelStore::open(&db)?.intern_labels(
            &mut db,
            &[commonfabric_core_kernel::Label {
                confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(did(&id(3)))]],
                ..Default::default()
            }],
        )?[0];
        let contract = plan
            .interface
            .requires
            .values()
            .find(|c| c.outputs.len() == 2)
            .unwrap();
        // The packed keys put Zulu first. The live text puts Alpha first.
        // Hiding Zulu must refuse even this one-element window.
        for (n, packed, name) in [(10, "a", "last"), (11, "z", "first")] {
            let lineage = LineageId([n; 32]);
            let member = db.configured_instance(lineage)?;
            let mut row = InterfaceRow {
                instance: *member.as_bytes(),
                plan: db.active_plan(lineage)?.unwrap().0,
                existence: 0,
                allow_skip: false,
                fields: Default::default(),
            };
            let mut kinds = std::collections::BTreeMap::new();
            for (&field, def) in &contract.outputs {
                let v = if def.name.current.index_key() == b"title" {
                    packed
                } else {
                    name
                };
                kinds.insert(FieldId(field.0), Kind::Text);
                row.fields.insert(
                    field.0,
                    InterfaceCell::Value(Labeled {
                        value: Value::text(&v.into()),
                        label: 0,
                    }),
                );
            }
            db.write(|w| {
                if hidden && n == 10 {
                    w.label_instance(member, private)?;
                }
                w.put_interface(Id::from_bytes([8; 32]), member, &row, &kinds, &[])
            })?;
        }
        let target = (
            id(7),
            *commonfabric_core_server::resolve::space_instance(&db)?.as_bytes(),
        );
        let position = db.reader()?.read(|s| Ok(s.image_positions()?.batch))?;
        db.park()?;
        if versions > 0 {
            let conn = rusqlite::Connection::open(installed::path(dir, 7))?;
            conn.execute("WITH RECURSIVE history(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM history WHERE n<?1)
                INSERT INTO interface_versions SELECT collection,occurrence,-n,NULL FROM interface_rows CROSS JOIN history", [versions])?;
        }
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

        for (index, scope) in [None, None, branch].into_iter().enumerate() {
            let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
            let request = ClientMessage::decode(&subscription(
                id(7),
                instance,
                lock.views.active["entry#default.[UI]"],
            ))?;
            measure::start();
            let reply = exchange(&mut tab, request.encode_scoped(scope)?).await;
            let work = measure::take();
            if index == 1 && !hidden {
                assert_eq!(
                    (work.plan_scans, work.plan_verifications),
                    (0, 0),
                    "{work:?}"
                );
                assert!(
                    work.interface_steps > 0 && work.interface_steps < 1000,
                    "{work:?}"
                );
                assert_eq!(
                    *baseline.get_or_insert(work.interface_steps),
                    work.interface_steps
                );
            }
            match ServerMessage::decode(&reply)? {
                ServerMessage::First(first) if !hidden => {
                    use commonfabric_core_protocol::payload::{Edit, decode_projection};
                    let values = decode_projection(&first.rows, false).unwrap();
                    let includes = |v: &str| {
                        values.values().flatten().any(|edit| {
                            let Edit::Update { fields, .. } = edit else {
                                return false;
                            };
                            fields
                                .values()
                                .flatten()
                                .any(|f| f.value == Some(Value::text(&v.into())))
                        })
                    };
                    assert!(
                        includes("first") && !includes("last"),
                        "{scope:?} {values:?}"
                    );
                }
                ServerMessage::Refusal(_) if hidden => {}
                other => panic!("{scope:?} hidden {hidden} {other:?}"),
            }
        }
        drop(admin);
        server.stop().await;
    }
    Ok(())
}
