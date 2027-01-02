//! Subscription membership, policy changes and presence under concurrent durable writes.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_ir::plan::{Prediction, executable_hash};
use commonfabric_core_protocol::presence::*;
use commonfabric_core_server::{
    presence::{Policy, PresenceHub, Principal, Publication::*, Session},
    protocol::Outcome,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const ROOM: Room = Room {
    space: [1; 32],
    owner: Owner::Row([2; 32]),
    field: 4,
    channel: Channel::Field,
};
const CARET: Room = Room {
    channel: Channel::Caret,
    ..ROOM
};
const LIMITS: PresenceLimits = PresenceLimits {
    max_presence_bytes: 64,
    max_presence_rate_per_sec: 30,
    max_room_entries: 200,
    max_principal_room_entries: 2,
    presence_flush_interval_ms: 16,
};

#[derive(Clone, Default)]
struct Decisions {
    denied: Rc<Cell<u8>>,
    reader: Rc<Cell<u8>>,
    reject_label: Rc<Cell<u8>>,
    checks: Rc<Cell<usize>>,
}

impl Policy for Decisions {
    fn may_read(&self, id: Session, _: &Room) -> bool {
        id[0] != self.denied.get()
    }
    fn may_write(&self, p: Principal, _: &Room) -> bool {
        p[0] != self.reader.get()
    }
    fn flows(&self, _: &Room, label: &[u8]) -> bool {
        self.checks.set(self.checks.get() + 1);
        label != [self.reject_label.get()]
    }
}

type Hub = PresenceHub<Decisions>;

fn hub() -> Hub {
    PresenceHub::new(LIMITS, Decisions::default()).unwrap()
}
fn join(h: &mut Hub, id: u8, p: u8) {
    h.connect([id; 32], [p; 32]);
    h.replace_subscription([id; 32], 1, [ROOM]);
}
fn publication(value: u8) -> Present {
    Present {
        room: ROOM,
        sub_id: 1,
        label: vec![1],
        value: Some(vec![value]),
    }
}
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn receive(h: &mut Hub, id: u8, room: Room, time: u64) -> Option<Update> {
    let mut update = None;
    h.flush([id; 32], room, ms(time), false, |m| {
        assert_eq!(m.room, room);
        update = Some(Presence::decode(&m.encode().unwrap()).unwrap().update);
        true
    });
    update
}
fn delta(h: &mut Hub, id: u8, time: u64) -> (Vec<Entry>, Vec<u64>) {
    let Some(Update::Delta { changed, removed }) = receive(h, id, ROOM, time) else {
        panic!("Missing delta")
    };
    (changed, removed)
}

#[test]
fn overlapping_windows_and_carets_preserve_distinct_sessions() {
    let mut h = hub();
    join(&mut h, 1, 8);
    join(&mut h, 2, 8);
    h.replace_subscription([1; 32], 2, [ROOM, CARET]);
    assert_eq!(h.publish([1; 32], publication(7), ms(0)), Applied);
    assert_eq!(h.publish([2; 32], publication(8), ms(0)), Applied);
    assert_eq!(
        h.publish(
            [1; 32],
            Present {
                room: CARET,
                ..publication(9)
            },
            ms(0)
        ),
        Dropped
    );
    assert_eq!(
        h.publish(
            [1; 32],
            Present {
                room: CARET,
                sub_id: 2,
                ..publication(9)
            },
            ms(0)
        ),
        Applied
    );
    join(&mut h, 3, 9);
    let (both, _) = delta(&mut h, 3, 0);
    assert_eq!(both.len(), 2);
    assert_eq!(both[0].principal, both[1].principal);
    assert_ne!(both[0].number, both[1].number);
    assert_eq!(delta(&mut h, 1, 0).0, [both[1].clone()]);
    assert_eq!(delta(&mut h, 2, 0).0, [both[0].clone()]);
    assert_eq!(receive(&mut h, 3, CARET, 0), None);
    h.replace_subscription([3; 32], 2, [CARET]);
    assert!(
        matches!(receive(&mut h,3,CARET,0),Some(Update::Delta{changed,..}) if changed.len()==1 && changed[0].value==[9])
    );
    h.replace_subscription([1; 32], 1, []);
    assert_eq!(receive(&mut h, 3, ROOM, 20), None);
    h.replace_subscription([1; 32], 2, [CARET]);
    assert_eq!(delta(&mut h, 3, 40).1, [both[0].number]);
    h.disconnect([2; 32]);
    assert_eq!(delta(&mut h, 3, 60).1, [both[1].number]);
    h.disconnect([3; 32]);
    assert_eq!(h.room_count(), 1);
    h.disconnect([1; 32]);
    assert_eq!(h.room_count(), 0);
}

#[test]
fn policy_changes_revoke_reads_writes_and_live_labels() {
    let p = Decisions::default();
    p.denied.set(3);
    p.reader.set(4);
    let mut h = PresenceHub::new(LIMITS, p.clone()).unwrap();
    for id in 1..=4 {
        join(&mut h, id, id);
    }
    let publish = |h: &mut Hub, id, label| {
        h.publish(
            [id; 32],
            Present {
                label: vec![label],
                ..publication(id)
            },
            ms(0),
        )
    };
    assert_eq!(publish(&mut h, 1, 1), Applied);
    assert_eq!(publish(&mut h, 2, 1), Applied);
    assert_eq!(p.checks.get(), 1);
    assert_eq!(publish(&mut h, 1, 0), NotRelayed);
    assert_eq!(publish(&mut h, 4, 1), NotRelayed);
    assert_eq!(publish(&mut h, 3, 1), Dropped);
    assert_eq!(receive(&mut h, 3, ROOM, 0), Some(Update::Refused));
    assert_eq!(receive(&mut h, 3, ROOM, 20), None);
    assert_eq!(receive(&mut h, 4, ROOM, 0), Some(Update::NotRelayed));
    assert_eq!(delta(&mut h, 4, 20).0.len(), 2);
    p.denied.set(1);
    p.reader.set(2);
    h.refresh_policy(ROOM.space);
    assert_eq!(receive(&mut h, 1, ROOM, 40), Some(Update::Refused));
    assert_eq!(delta(&mut h, 4, 40).1, [1, 2]);
    assert!(delta(&mut h, 3, 40).0.is_empty());
    assert_eq!(publish(&mut h, 3, 1), Applied);
    assert_eq!(delta(&mut h, 4, 60).0[0].number, 3);
    p.reject_label.set(1);
    h.refresh_policy(ROOM.space);
    assert_eq!(delta(&mut h, 4, 80).1, [3]);
}

#[test]
fn size_rate_and_capacity_are_local_to_the_publisher() {
    let mut h = PresenceHub::new(
        PresenceLimits {
            max_room_entries: 3,
            max_presence_rate_per_sec: 2,
            ..LIMITS
        },
        Decisions::default(),
    )
    .unwrap();
    for id in 1..=6 {
        join(&mut h, id, if id <= 3 { 1 } else { id });
    }
    assert_eq!(
        h.publish(
            [1; 32],
            Present {
                value: Some(vec![0; 65]),
                ..publication(1)
            },
            ms(0)
        ),
        Dropped
    );
    for id in [1, 2, 4] {
        assert_eq!(h.publish([id; 32], publication(id), ms(0)), Applied);
    }
    assert_eq!(h.publish([1; 32], publication(9), ms(10)), Applied);
    assert_eq!(h.publish([1; 32], publication(10), ms(20)), Dropped);
    assert_eq!(delta(&mut h, 6, 20).0[0].value, [9]);
    assert_eq!(h.publish([1; 32], publication(11), ms(1000)), Applied);
    assert_eq!(delta(&mut h, 6, 1000).0[0].value, [11]);
    assert_eq!(h.publish([5; 32], publication(5), ms(1000)), NotRelayed);
    assert_eq!(receive(&mut h, 5, ROOM, 1000), Some(Update::NotRelayed));
    assert_eq!(receive(&mut h, 6, ROOM, 1020), None);
    assert_eq!(
        h.publish(
            [4; 32],
            Present {
                value: None,
                ..publication(0)
            },
            ms(1020)
        ),
        Applied
    );
    assert_eq!(h.publish([3; 32], publication(3), ms(1020)), NotRelayed);
    assert_eq!(receive(&mut h, 3, ROOM, 1020), Some(Update::NotRelayed));
    assert_eq!(h.publish([5; 32], publication(5), ms(1021)), Applied);
    let (changed, removed) = delta(&mut h, 6, 1040);
    assert_eq!(removed, [3]);
    assert_eq!(changed[0].number, 4);
}

#[test]
fn frames_and_backpressure_defer_deltas_across_clear_and_upgrade() {
    let mut h = hub();
    join(&mut h, 1, 1);
    join(&mut h, 2, 2);
    h.publish([1; 32], publication(1), ms(0));
    assert_eq!(delta(&mut h, 2, 0).0[0].number, 1);
    h.publish([1; 32], publication(2), ms(1));
    assert_eq!(receive(&mut h, 2, ROOM, 15), None);
    assert!(!h.flush([2; 32], ROOM, ms(16), true, |_| panic!("Frame pending")));
    assert!(!h.flush([2; 32], ROOM, ms(17), false, |_| false));
    h.publish([1; 32], publication(3), ms(18));
    assert_eq!(delta(&mut h, 2, 18).0[0].value, [3]);
    for t in 1..=1000 {
        h.publish(
            [1; 32],
            Present {
                value: None,
                ..publication(0)
            },
            ms(t * 1000),
        );
        h.publish([1; 32], publication(5), ms(t * 1000));
        assert_eq!(h.tracked_entries([2; 32]), 1);
    }
    let (changed, removed) = delta(&mut h, 2, 1_000_000);
    assert_eq!(removed, [1]);
    assert_eq!(changed[0].number, 1001);
    h.reset_room(&ROOM);
    h.publish([1; 32], publication(6), ms(1_000_001));
    let (changed, removed) = delta(&mut h, 2, 1_000_016);
    assert_eq!(removed, [1001]);
    assert_eq!(changed[0].number, 1002);
}

const MARKER: &[u8] = b"presence-only-marker-58-59";

async fn load() {
    let mut h = hub();
    for id in 1..=201 {
        join(&mut h, id, id);
    }
    let mut clock = tokio::time::interval(Duration::from_secs(1) / 30);
    for tick in 0..300u64 {
        clock.tick().await;
        let time = tick * 1000 / 30;
        let mut value = MARKER.to_vec();
        value.extend(tick.to_le_bytes());
        for id in 1..=200 {
            assert_eq!(
                h.publish(
                    [id; 32],
                    Present {
                        value: Some(value.clone()),
                        ..publication(id)
                    },
                    ms(time)
                ),
                Applied
            );
        }
        if tick == 0 {
            assert_eq!(delta(&mut h, 201, 0).0.len(), 200);
        }
        // Other viewers keep reading while viewer 201 stalls.
        let viewer = (tick % 200 + 1) as u8;
        assert_eq!(delta(&mut h, viewer, time).0.len(), 199);
        assert_eq!(h.tracked_entries([201; 32]), 200);
    }
    clock.tick().await;
    // The transport reports keepalive loss using the same lease teardown as close.
    h.disconnect([1; 32]);
    h.disconnect([2; 32]);
    let (changed, removed) = delta(&mut h, 201, 10000);
    assert_eq!(removed, [1, 2]);
    assert_eq!(changed.len(), 198);
    assert!(
        changed
            .iter()
            .all(|e| e.value[MARKER.len()..] == 299u64.to_le_bytes())
    );
    assert_eq!(receive(&mut h, 201, ROOM, 10016), None);
    drop(h);
    let mut restarted = hub();
    assert_eq!(restarted.room_count(), 0);
    for id in 3..=201 {
        join(&mut restarted, id, id);
        assert_eq!(restarted.publish([id; 32], publication(id), ms(0)), Applied);
    }
    assert_eq!(delta(&mut restarted, 201, 0).0.len(), 198);
}

async fn durable_frames(root: &std::path::Path, loaded: bool) -> [Vec<Duration>; 2] {
    use commonfabric_core_server::protocol::{
        ClientMessage, ServerMessage, ViewWindow, WindowMessage,
    };
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    let hash = executable_hash(&plan).unwrap();
    installed::synthetic(root, 1, &plan);
    let (addr, stop, server) = installed::serve(root).await;
    let (mut peer, _) = socket::connect(addr, 1, hash, 1, true).await;
    let (mut viewer, _) = socket::connect(addr, 1, hash, 1, true).await;
    let window = ClientMessage::Window(WindowMessage {
        sub_id: 1,
        request_id: 43,
        window: ViewWindow {
            cursor: vec![],
            count: 128,
        },
    });
    viewer
        .send(Message::Binary(window.encode().unwrap().into()))
        .await
        .unwrap();
    assert!(matches!(
        socket::receive(&mut viewer).await,
        ServerMessage::Frame(_)
    ));
    let path = installed::path(root, 1);
    let backup = root.join("backup.sqlite");
    let mut samples = [vec![], vec![]];
    let events = async {
        let mut cadence = tokio::time::interval(ms(200));
        for id in 0..48u8 {
            cadence.tick().await;
            let event = socket::browser_event(&peer, 1, hash, &[id]);
            let bytes = commonfabric_core_abi::Core::encode_event(&event).unwrap();
            let start = Instant::now();
            peer.send(Message::Binary(bytes.into())).await.unwrap();
            let (ack, frame) = tokio::join!(
                async {
                    let reply = socket::outcome(&mut peer, &[id]).await;
                    assert!(matches!(reply, Outcome::Committed { .. }), "{reply:?}");
                    start.elapsed()
                },
                async {
                    let ServerMessage::Frame(frame) = socket::receive(&mut viewer).await else {
                        panic!("Missing viewer frame")
                    };
                    assert!(!frame.deltas.is_empty());
                    start.elapsed()
                }
            );
            samples[0].push(ack);
            samples[1].push(frame);
            if id == 24 {
                let db = rusqlite::Connection::open(&path).unwrap();
                db.execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
                    .unwrap();
            }
        }
    };
    let relay = loaded.then(|| {
        tokio::task::spawn_blocking(|| tokio::runtime::Handle::current().block_on(load()))
    });
    tokio::time::timeout(Duration::from_secs(90), events)
        .await
        .expect("Waiting for durable replies and viewer frames");
    if let Some(task) = relay {
        task.await.unwrap();
    }
    drop(viewer);
    drop(peer);
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    for file in [path, backup] {
        let db = rusqlite::Connection::open(&file).unwrap();
        let (count, hits): (u64, u64) = db
            .query_row(
                "SELECT count(*),sum(instr(record,?1)>0) FROM batch_log",
                [MARKER],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(count > 0);
        assert_eq!(hits, 0);
        assert!(
            !std::fs::read(file)
                .unwrap()
                .windows(MARKER.len())
                .any(|w| w == MARKER)
        );
    }
    for times in &mut samples {
        times.sort_unstable();
    }
    samples
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_hundred_publishers_do_not_block_durable_frames_or_enter_backups() {
    let baseline = durable_frames(tempfile::tempdir().unwrap().path(), false).await;
    let loaded = durable_frames(tempfile::tempdir().unwrap().path(), true).await;
    for (name, samples) in [("baseline", baseline), ("presence", loaded)] {
        for (metric, times) in ["commit acknowledgment", "viewer frame"]
            .into_iter()
            .zip(samples)
        {
            assert_eq!(times.len(), 48);
            println!(
                "{name} {metric} (48 events) p50 {:?}, p95 {:?}",
                times[23], times[45]
            );
        }
    }
}

#[test]
fn a_blocked_revocation_precedes_the_regranted_snapshot() {
    let policy = Decisions::default();
    let mut h = PresenceHub::new(LIMITS, policy.clone()).unwrap();
    join(&mut h, 1, 1);
    join(&mut h, 2, 2);
    h.publish([2; 32], publication(2), ms(0));
    assert_eq!(delta(&mut h, 1, 0).0.len(), 1);
    policy.denied.set(1);
    h.refresh_policy(ROOM.space);
    assert!(!h.flush([1; 32], ROOM, ms(20), false, |_| false));
    h.disconnect([2; 32]);
    policy.denied.set(0);
    h.refresh_policy(ROOM.space);
    assert_eq!(receive(&mut h, 1, ROOM, 40), Some(Update::Refused));
    assert!(delta(&mut h, 1, 60).0.is_empty());
}

#[test]
fn repeated_write_refusals_never_starve_peer_removals() {
    let policy = Decisions::default();
    policy.reader.set(1);
    let mut h = PresenceHub::new(LIMITS, policy).unwrap();
    join(&mut h, 1, 1);
    join(&mut h, 2, 2);
    h.publish([2; 32], publication(2), ms(0));
    assert_eq!(delta(&mut h, 1, 0).0.len(), 1);
    h.disconnect([2; 32]);
    assert_eq!(h.publish([1; 32], publication(1), ms(20)), NotRelayed);
    assert_eq!(receive(&mut h, 1, ROOM, 20), Some(Update::NotRelayed));
    assert_eq!(h.publish([1; 32], publication(1), ms(40)), NotRelayed);
    assert_eq!(delta(&mut h, 1, 40).1, [1]);
    assert_eq!(receive(&mut h, 1, ROOM, 60), Some(Update::NotRelayed));
}

#[tokio::test]
async fn welcome_sends_limits_only_to_sessions_listing_presence() {
    use commonfabric_core_protocol::session::{ClientKind, Control, Open};
    use commonfabric_core_server::{
        auth::{Auth, PROTOCOL},
        http::serve_directory,
        lifecycle::{SessionConfig, open_proof},
    };
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };

    let mut config = SessionConfig::default();
    config.features.offers.push(FEATURE.into());
    assert!(Auth::new(socket::key(99), config).is_err());
    let mut config = SessionConfig {
        presence: Some(LIMITS),
        ..Default::default()
    };
    config.features.offers.push(FEATURE.into());
    let auth = Auth::new(socket::key(99), config).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let public = dir.path().join("public");
    let spaces = dir.path().join("spaces");
    std::fs::create_dir(&public).unwrap();
    std::fs::create_dir(&spaces).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(serve_directory(
        listener,
        public,
        auth,
        spaces,
        Default::default(),
        Default::default(),
        async {
            let _ = done.await;
        },
    ));
    for supported in [true, false] {
        let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (mut ws, _) = connect_async(request).await.unwrap();
        let Control::Challenge {
            nonce, identity, ..
        } = Control::decode(&ws.next().await.unwrap().unwrap().into_data()).unwrap()
        else {
            panic!("Missing challenge")
        };
        let signer = socket::key(1);
        let mut understands = vec!["base".into()];
        if supported {
            understands.push(FEATURE.into())
        }
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            understands,
            requires: vec![],
            client_nonce: [1; 16],
            keys: vec![],
            signing_key: signer.public_key().to_vec(),
            signature: open_proof(&signer, &nonce, &identity, &addr.to_string()).unwrap(),
            chain: vec![],
            scope: None,
            client: None,
        });
        ws.send(Message::Binary(open.encode().unwrap().into()))
            .await
            .unwrap();
        let (welcome, limits) =
            Control::decode_with_presence(&ws.next().await.unwrap().unwrap().into_data()).unwrap();
        assert!(matches!(welcome, Control::Welcome { .. }));
        assert_eq!(limits, supported.then_some(LIMITS));
    }
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

/// The same verified plan drives local paint, remote entries and settlement.
#[test]
fn t_client_28_compiled_drag_publishes_only_confirmed_presence() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_exec::{
        client::{BrowserCore, Frame, Gesture, Outcome as ResultKind, Settlement},
        render::{Change, InstanceRef},
    };
    use commonfabric_core_ir::plan::{
        FieldId, FieldUse, InputId, RelationId, ViewId, decode_hashed_executable,
    };
    use commonfabric_core_store::schema::{Value, outcome::ReasonClass};
    let src = r#"
    import {handler,pattern,present,type Presence,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
    interface State { pointer:Presence<number>; saved:Default<number,0> }
    const move=handler<void,State>((_,s)=>{s.pointer=3;});
    const drop=handler<void,State>((_,s)=>{s.saved=3;s.pointer=undefined;});
    export const Board=pattern((s:PatternState<State>)=>({[UI]:<div>
        <button onClick={move(s)}>move</button>
        <button onClick={drop(s)}>drop</button>
        <strong>{s.saved}</strong>
        {present(s.pointer).length===0 && <p>Idle</p>}
        {present(s.pointer).map(e=><span>{e.own ? e.value : s.saved + e.value}</span>)}
    </div>}));
    "#;
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), src.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let root = &compiled.root;
    let mut first = fixture::baseline(&plan);
    first.subscription.view = ViewId(lock.views.active[&format!("{root}.[UI]")]);
    first.subscription.space = vec![1; 32];
    first.subscription.instance = vec![2; 32];
    first.policy.instance = [2; 32];
    for (scope, name) in [("Presence", "pointer"), ("PerSpace", "saved")] {
        let relation = RelationId(lock.relations.active[&format!("{root}/{scope}")]);
        let field = FieldId(lock.fields[&relation.0].active[name]);
        for kind in ["input", "state"] {
            let input = InputId(lock.exports.active[&format!("{kind}:{root}.{name}")]);
            if plan.inputs.contains_key(&input) {
                first
                    .policy
                    .inputs
                    .insert(input, FieldUse { relation, field });
            }
        }
        if name == "saved" {
            first.rows[0].relation = relation;
            first.rows[0].row.fields = [(field.0, Value::Number(0))].into();
        }
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let initial = core.tick(0.).unwrap();
    let Change::Mount { instance, .. } = initial.changes[0] else {
        panic!("missing root")
    };
    let (idle, key) = initial
        .changes
        .iter()
        .find_map(|change| match change {
            Change::ListInsert { list, key, .. } => Some((list.clone(), *key)),
            _ => None,
        })
        .expect("empty room shows the idle message");
    let value = Value::Number(3f64.to_bits());
    let field = core.publications()[0].field;
    core.replace_presence(1, field, vec![(17, [7; 32], value.clone())])
        .unwrap();
    let remote = core.tick(0.25).unwrap();
    assert!(remote.changes.contains(&Change::ListRemove {
        list: idle.clone(),
        key
    }));
    core.replace_presence(1, field, vec![]).unwrap();
    let empty = core.tick(0.5).unwrap();
    assert!(empty.changes.iter().any(|c| {
        matches!(c, Change::ListInsert { list, key: again, .. } if *list == idle && *again == key)
    }));
    let click = |binding| Gesture {
        instance: InstanceRef::Explicit(instance),
        binding,
        event_type: "click".into(),
        handles: Default::default(),
        payload: Default::default(),
    };
    let drag = core.submit(click(0), 1.).unwrap();
    assert!(drag.event.is_none());
    assert!(
        drag.render
            .changes
            .iter()
            .any(|c| matches!(c, Change::ListInsert { .. }))
    );
    assert!(
        drag.render
            .changes
            .contains(&Change::ListRemove { list: idle, key })
    );
    let rooms = core.publications();
    assert_eq!(rooms.len(), 1);
    assert_eq!(rooms[0].value.as_ref(), Some(&value));
    core.replace_presence(1, rooms[0].field, vec![(17, [7; 32], value.clone())])
        .unwrap();
    assert!(
        core.tick(2.)
            .unwrap()
            .changes
            .iter()
            .any(|c| matches!(c,Change::ListInsert{key,..} if key.as_bytes()[31]==17))
    );
    let denied = ResultKind::Refused(
        commonfabric_core_store::schema::outcome::ReceivedReason::plain(ReasonClass::Guard),
    );
    for (sequence, outcome) in [(2, denied), (3, ResultKind::Committed)] {
        let refused = matches!(outcome, ResultKind::Refused(_));
        let drop = core.submit(click(1), 3.).unwrap();
        assert!(
            drop.render
                .changes
                .iter()
                .any(|c| matches!(c, Change::ListRemove { .. }))
        );
        let event = drop.event.unwrap();
        assert!(event.session_values.fields.is_empty());
        assert_eq!(core.publications()[0].value.as_ref(), Some(&value));
        core.frame(Frame {
            sequence,
            deltas: vec![],
            plans: vec![],
            settlements: vec![Settlement {
                id: event.id,
                outcome,
                allocations: vec![],
            }],
        })
        .unwrap();
        let settled = core.tick(4.).unwrap();
        assert_eq!(
            settled
                .changes
                .iter()
                .any(|c| matches!(c, Change::ListInsert { .. })),
            refused
        );
        assert_eq!(core.publications()[0].value.is_some(), refused);
    }
}

#[test]
fn regression_guest_receives_present_points() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_exec::{client::BrowserCore, render::Change};
    use commonfabric_core_ir::plan::{
        FieldId, FieldUse, InputId, RelationId, ViewId, decode_hashed_executable,
    };
    use commonfabric_core_store::schema::Value;
    let src = r#"
import {pattern, type PatternState, type Presence, present, guest, UI} from "@commonfabric/pattern-language";
type Point = { name:string; x:number; y:number; focus:string };
interface BoardContract { inputs: { pointers: Point[] }; verbs: {} }
const Board = guest<BoardContract>({document:"./index.html",script:"./guest.js"});
export default pattern((s: PatternState<{pointer: Presence<Point>}>) => ({
  [UI]: <Board pointers={present(s.pointer).map(entry => entry.value)} />
}));"#;
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), src.into()),
            ("index.html".into(), "<main></main>".into()),
            ("guest.js".into(), "// guest".into()),
        ]
        .into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let root = &compiled.root;
    let mut first = fixture::baseline(&plan);
    first.subscription.view = ViewId(lock.views.active[&format!("{root}.[UI]")]);
    first.subscription.space = vec![1; 32];
    first.subscription.instance = vec![2; 32];
    first.policy.instance = [2; 32];
    first.rows.clear();
    let relation = RelationId(lock.relations.active[&format!("{root}/Presence")]);
    let field = FieldId(lock.fields[&relation.0].active["pointer"]);
    let column = FieldUse { relation, field };
    for kind in ["input", "state"] {
        if let Some(&id) = lock.exports.active.get(&format!("{kind}:{root}.pointer"))
            && plan.inputs.contains_key(&InputId(id))
        {
            first.policy.inputs.insert(InputId(id), column.clone());
        }
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    core.tick(0.).unwrap();
    let point = Value::Record(
        [
            (0, Value::Text(b"board".to_vec())),
            (1, Value::Text(b"Ada".to_vec())),
            (2, Value::Number(1f64.to_bits())),
            (3, Value::Number(2f64.to_bits())),
        ]
        .into(),
    );
    core.replace_presence(1, field.0, vec![(17, [7; 32], point)])
        .unwrap();
    let updates = core.tick(1.).unwrap();
    use commonfabric_core_exec::Value as Runtime;
    assert!(
        updates.changes.iter().any(|c| {
            let Change::SetHole { value, .. } = c else {
                return false;
            };
            let Runtime::Array(points) = value.value.as_ref() else {
                return false;
            };
            let [point] = points.as_slice() else {
                return false;
            };
            let Runtime::Record(fields) = point.value.as_ref() else {
                return false;
            };
            *fields[&1].value == Runtime::Text("Ada".into())
        }),
        "{:?}",
        updates.changes
    );
}

mod projected {
    use super::fixture;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_exec::{
        Value as Runtime,
        client::{BrowserCore, ConfirmedDelta, First, Frame, Gesture, views},
        render::{Change, InstanceRef},
    };
    use commonfabric_core_ir::{
        identity::Id,
        plan::{InputId, Number, ViewId, decode_executable},
    };
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_store::schema::Value;

    fn board(pointer_type: &str) -> (First, u32) {
        let src = r#"
import {handler, pattern, present, type Presence, type PatternState, type Default, UI} from "@commonfabric/pattern-language";
type Pin = { label: string };
interface State { pointer: Presence<POINT>; pins: Default<Pin[], []> }
const point = handler<void, State>((_, s) => { s.pointer = 4; });
export const Board = pattern((s:PatternState<State>) => ({
  [UI]: <main>
    <b>{present(s.pointer).length}</b><span>{s.pins.length}</span>
    <button onClick={point(s)}>Point</button>
  </main>
}));"#;
        let response = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), src.replace("POINT", pointer_type))].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let root = &compiled.root;
        let lock = &compiled.updated_lock;
        let view = ViewId(lock.views.active[&format!("{root}.[UI]")]);
        let pointer = plan.queries[&plan.views[&view].query]
            .presence_fields(&plan)
            .into_iter()
            .next()
            .unwrap();
        let mut first = fixture::baseline(&plan);
        first.subscription.view = view;
        first.subscription.space = vec![1; 32];
        first.subscription.instance = vec![2; 32];
        first.rows.clear();
        for kind in ["input", "state"] {
            if let Some(&id) = lock.exports.active.get(&format!("{kind}:{root}.pointer"))
                && plan.inputs.contains_key(&InputId(id))
            {
                first.policy.inputs.insert(InputId(id), pointer.clone());
            }
        }
        (first, pointer.field.0)
    }

    // The browser receives two checked numbers and no backing pin rows.
    fn image(view: ViewId, count: f64) -> views::Image {
        let number = |n: f64| views::Field {
            wrapped: false,
            reason: None,
            value: Some(Value::Number(n.to_bits())),
            labels: vec![Default::default()],
            references: Default::default(),
        };
        let mut output = views::Output::default();
        output.rows.push(views::Row {
            id: Id::from_bytes([3; 32]),
            label: Default::default(),
            fields: [(0, number(0.)), (1, number(count))].into(),
        });
        [((view, 0), output)].into()
    }

    fn mount(first: First, image: &views::Image) -> BrowserCore {
        let mut core = BrowserCore::default();
        core.first_with_views(
            first,
            vec![],
            vec![],
            views::diff(&Default::default(), image),
        )
        .unwrap();
        core
    }

    fn count(changes: &[Change], n: f64) {
        let expected = Runtime::Number(Number::new(n));
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, Change::SetHole {value,..} if *value.value == expected)),
            "{changes:?}"
        );
    }

    fn withheld(changes: &[Change]) {
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, Change::ViewRefused { .. })),
            "{changes:?}"
        );
        assert!(!changes.iter().any(|c| matches!(c, Change::SetHole { .. })));
    }

    #[test]
    fn an_empty_room_does_not_release_a_private_count() {
        let (first, _) = board("number");
        let view = first.subscription.view;
        let mut hidden = image(view, 9.);
        hidden.get_mut(&(view, 0)).unwrap().rows[0]
            .label
            .confidentiality = vec![vec![Atom::User("other".into())]];
        let mut core = mount(first, &hidden);
        withheld(&core.tick(0.).unwrap().changes);
    }

    #[test]
    fn a_missing_binding_does_not_prove_a_room_with_a_default_is_empty() {
        let (mut first, _) = board("Default<number, 4>");
        first.policy.inputs.clear();
        let one = image(first.subscription.view, 1.);
        let mut core = mount(first, &one);
        withheld(&core.tick(0.).unwrap().changes);
    }

    #[test]
    fn a_remote_entry_excludes_the_checked_count_until_the_room_clears() {
        let (first, field) = board("number");
        let view = first.subscription.view;
        let one = image(view, 1.);
        let mut core = mount(first, &one);
        let initial = core.tick(0.).unwrap();
        count(&initial.changes, 1.);
        core.replace_presence(1, field, vec![(17, [7; 32], Value::Number(3f64.to_bits()))])
            .unwrap();
        let joined = core.tick(1.).unwrap();
        withheld(&joined.changes);
        assert!(
            joined
                .changes
                .iter()
                .any(|c| matches!(c, Change::Unmount { .. }))
        );
        core.frame_with_views(
            Frame {
                sequence: 2,
                plans: vec![],
                settlements: vec![],
                deltas: vec![ConfirmedDelta {
                    session: vec![],
                    subscription: 1,
                    space_position: 2,
                    user_position: None,
                    policy: None,
                    request_id: None,
                    window: None,
                    edits: vec![],
                }],
            },
            vec![],
            [(1, views::diff(&one, &image(view, 2.)))].into(),
        )
        .unwrap();
        assert!(core.tick(2.).unwrap().changes.is_empty());
        core.replace_presence(1, field, vec![]).unwrap();
        count(&core.tick(3.).unwrap().changes, 2.);
    }

    #[test]
    fn an_unsupported_local_point_leaves_the_board_mounted_and_unpublished() {
        let (first, _) = board("number");
        let one = image(first.subscription.view, 1.);
        let mut core = mount(first, &one);
        let initial = core.tick(0.).unwrap();
        count(&initial.changes, 1.);
        let Change::Mount { instance, .. } = initial.changes[0] else {
            panic!("expected mounted board")
        };
        let point = Gesture {
            instance: InstanceRef::Explicit(instance),
            binding: 0,
            event_type: "click".into(),
            handles: Default::default(),
            payload: Default::default(),
        };
        assert!(matches!(
            core.submit(point, 1.),
            Err(commonfabric_core_exec::Refusal::Missing)
        ));
        assert!(core.publications()[0].value.is_none());
        assert!(core.tick(2.).unwrap().changes.is_empty());
    }
}
