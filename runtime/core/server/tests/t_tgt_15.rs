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
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, template_hash};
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
 title:Default<string,"Room">;
 saved:TrustedActionWrite<Default<string,"">,typeof send>;
 alias?:Wish<string,"home","alias">;
 items:PerSpace<Default<{rank:number}[],[]>>;
 files:PerSpace<Default<{file:BlobRef}[],[]>>;
 cards:Members<Card>;
};
const send=handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
export default pattern((s:PatternState<State>)=>({
 send:send(s),saved:s.saved,
 page:s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50),
 [UI]:<div>{s.title}<cf-input discloses={[s.title]} oncf-submit={send(s)}/>{s.saved}
 <a href="https://example.com">Link</a>
 <span>{s.alias??"Guest"} {myRole()==="owner"?"Owner":"Writer"}</span>
 {s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50).map(item=><span>{item.rank}</span>)}
 {s.files.map(item=><img src={item.file} alt="file"/>)}
 {s.cards.map(card=><span>{card.title}</span>)}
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

fn setup_board(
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
    board::populate(dir, &lock, &plan, size);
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
    use commonfabric_core_kernel::trusted::{
        SignedGesture,
        interaction::{Binding, Review, discloses_digest, snapshot_digest},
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
    for _ in 0..n {
        let _relation = rows.u32().unwrap();
        let id = rows.fixed::<32>().unwrap();
        assert_eq!(rows.u64().unwrap(), 0);
        assert_eq!(rows.u32().unwrap(), 0);
        assert_eq!(rows.byte().unwrap(), 1);
        let rank = rows.u64().unwrap();
        assert_eq!(id[..8], rank.to_be_bytes());
        assert_eq!(rows.byte().unwrap(), 0);
        assert_eq!(rows.u32().unwrap(), 1);
        let _field = rows.u32().unwrap();
        assert_eq!(rows.u32().unwrap(), 0);
        assert_eq!(rows.byte().unwrap(), 1);
        assert_eq!(rows.byte().unwrap(), 3);
        assert_eq!(rows.u64().unwrap(), (rank as f64).to_bits());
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
    let signature = key(1)
        .try_sign(format!("cf-gesture\n{payload}").as_bytes())
        .unwrap()
        .to_vec();
    let mut path = first.sub_id.to_le_bytes().to_vec();
    path.extend(template.view.0.to_le_bytes());
    path.extend(SignedGesture { payload, signature }.encode_evidence());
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
                .any(|f| matches!(f,Some(Stored::Blob(b)) if b.hash==[33;32]))
        );
        assert_eq!(n, 50);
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
        space: key(if burst.is_some() { 10 } else { 7 })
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

async fn scale(dir: &Path, size: u64) -> (u64, u64) {
    let (lock, plan, hash) = setup_board(dir, size, &[1, 2]);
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
    // Warm the writer epoch, ingress block and restore journal on the live socket.
    let warm = reviewed(&first, &session, instance, &plan, hash.0, 76, None);
    let frame = FrameMessage::decode_batch(&exchange(&mut browser, warm).await)
        .unwrap()
        .0;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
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
    eprintln!(
        "reviewed in one message, {} rows materialized",
        w.materialized
    );
    assert_eq!(w.messages, [41]);
    assert!(w.materialized > 0 && w.materialized < 150);
    assert_eq!((w.syncs, w.journal, w.other_syncs), (1, 1, 0), "{w:?}");
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    let mut peer = server.connect(2).await;
    measure::start();
    commit(
        &mut peer,
        (id(7), *reserved.as_bytes()),
        55,
        SpaceVerb::Leave,
    )
    .await;
    let w = measure::take();
    assert_eq!((w.syncs, w.journal, w.other_syncs), (1, 1, 0), "{w:?}");
    drop((browser, peer));
    server.stop().await;
    if size == 100 {
        check_restore(dir, &backup);
    }
    let log = fs::read_to_string(std::env::var_os("CF_WORK_LOG").unwrap()).unwrap();
    let event = log
        .lines()
        .rev()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .filter(|v| v["request"] == "event")
        .nth(1)
        .unwrap();
    eprintln!("{size} rows {event}, reviewed and leave each 1 space + 1 restore sync");
    assert_eq!(event["writer"]["syncs"], 1);
    let reads = (
        event["rows_read"].as_u64().unwrap(),
        event["writer"]["rows_read"].as_u64().unwrap(),
    );
    assert!(reads.0 > 0 && reads.1 > 0 && reads.0 + reads.1 < 512);
    reads
}
#[tokio::test]
async fn t_tgt_15_reviewed_action_scaling_and_sync_counts() {
    if !measure::child() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    burst(tmp.path(), true).await;
    let mut baseline = None;
    for size in [100, 1000, 10000] {
        let tmp = tempfile::tempdir().unwrap();
        let reads = scale(tmp.path(), size).await;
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
        space::arguments,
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
    let server = Server::start(dir, 99).await;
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

    let (browser, session) = signed_socket(&server).await;
    let (mut browser, _) = socket::subscription(
        browser,
        target.0.to_vec(),
        instance.to_vec(),
        false,
        lock.views.active["entry#Board.title"],
    )
    .await;
    let signer = key(1);
    let target = wire::Target {
        instance,
        handler: lock.exports.active["verb:entry#Board.edit"],
        owning_row: None,
    };
    let mut setter = Setter::new(session.clone(), key(10).public_key(), target, hash).unwrap();
    let args = |v: &str| arguments(&[(0, call::Value::text(&v.into()))].into()).unwrap();
    let t = now();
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
            space: id(10).to_vec(),
            instance: instance.to_vec(),
            view: lock.views.active["entry#Board.[UI]"],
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
    measure::start();
    let mut seal = None;
    let count = if paired { 2 } else { 32 };
    for i in 1..=count {
        let mut frames = setter
            .edit(&signer, t + i, [2; 16], 2, 2, args(&format!("Edit {i}")))
            .unwrap();
        if i == 1 && !paired {
            wire_bounds(&frames[0]);
        }
        let preview = exchange(&mut browser, frames.remove(0)).await;
        let (_, marks) = FrameMessage::decode_live(&preview).unwrap();
        assert!(
            !marks.is_empty(),
            "{:?}",
            FrameMessage::decode_batch(&preview)
        );
        assert_eq!(marks[0].kind, LiveKind::Provisional);
        seal = frames.pop();
    }
    let w = measure::take();
    assert_eq!(w.messages, vec![39; count as usize]);
    assert_eq!(
        (w.syncs, w.journal, w.other_syncs, w.verifies),
        (0, 0, 0, 0)
    );
    measure::start();
    let seal = seal.unwrap_or_else(|| setter.seal(&signer, now()).unwrap());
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
            &plan,
            hash,
            77,
            Some(wire::SealedBurst::Live(burst)),
        )
    } else {
        seal
    };
    let reply = exchange(&mut browser, bytes).await;
    let (frame, marks) = FrameMessage::decode_live(&reply).unwrap();
    assert!(marks.iter().any(|mark| mark.kind == LiveKind::Sealed));
    let w = measure::take();
    eprintln!(
        "after {count} micros with zero syncs, paired {paired}, {} verification, {} space sync, {} directory bytes",
        w.verifies, w.syncs, w.directory_bytes
    );
    assert_eq!(w.messages, [if paired { 41 } else { 40 }]);
    assert_eq!(
        (w.syncs, w.journal, w.other_syncs, w.verifies),
        (1, 0, 0, 1)
    );
    assert_eq!(frame.outcomes.len(), if paired { 2 } else { 1 });
    assert_eq!(frame.outcomes[0].client_event_id, [2; 16]);
    if paired {
        assert_eq!(w.directory_bytes, 0);
        assert_eq!(w.changed, 1);
        assert_eq!(frame.outcomes[1].client_event_id, [77; 32]);
        assert!(
            matches!(&frame.outcomes[1].kind,Outcome::Refused{reason} if reason.class()==call::ReasonClass::Evidence),
            "{frame:?}"
        );
    }
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    drop(browser);
    server.stop().await;
    let db = rusqlite::Connection::open(installed::path(dir, 10)).unwrap();
    let count:i64=db.query_row("SELECT count(*) FROM events WHERE batch=(SELECT batch FROM events WHERE retry_key=?1) AND retry_key IN (?1,?2) AND outcome IS NOT NULL",rusqlite::params![[2u8;16],[77u8;32]],|r|r.get(0)).unwrap();
    assert_eq!(count, if paired { 2 } else { 1 });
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
    if !measure::child() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (lock, _, _) = setup_board(dir, 10000, &(1..=18).collect::<Vec<_>>());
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
    let mut tabs = vec![];
    let mut principals = std::collections::BTreeSet::new();
    for i in 1..=18 {
        assert!(principals.insert(id(i)));
        tabs.push(server.connect(i).await);
    }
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
    // Exercise the socket buffers and the page allocator before retaining any
    // windows. The next request on each socket follows its unsubscribe.
    for tab in &mut tabs {
        assert!(matches!(
            ServerMessage::decode(&exchange(tab, request.clone()).await),
            Ok(ServerMessage::First(_))
        ));
    }
    for tab in &mut tabs {
        tab.send(Message::Binary(
            ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 })
                .encode()
                .unwrap()
                .into(),
        ))
        .await
        .unwrap();
        let describe = commonfabric_core_protocol::describe::Describe {
            request_id: 45,
            instance,
            space: id(7),
        };
        commonfabric_core_protocol::describe::Described::decode(
            &exchange(tab, describe.encode().unwrap()).await,
        )
        .unwrap();
    }
    // The page names only PerSpace rows. No user partition or Home
    // input participates as the authenticated viewer changes.
    let mut before = (0, 0);
    for (i, tab) in tabs.iter_mut().enumerate() {
        if i == 2 {
            measure::memory();
            before = measure::memory();
        }
        let reply = exchange(tab, request.clone()).await;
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
    }
    let after = measure::memory();
    let arena = after.0.saturating_sub(before.0);
    let rss = after.1.saturating_sub(before.1);
    eprintln!(
        "F42 before {before:?} after {after:?} arena {arena} rss {rss}, per class {:.2} arena {:.2} RSS",
        arena as f64 / 16.,
        rss as f64 / 16.
    );
    assert!(arena <= 16 * 65536 && rss <= 16 * 65536);
    drop(tabs);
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
        let mut id = [0; 32];
        id[..2].copy_from_slice(&[0xfa, 0xce]);
        id[28..].copy_from_slice(&n.to_be_bytes());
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
    drop((tabs, client));
    server.stop().await;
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
    Ok(())
}
