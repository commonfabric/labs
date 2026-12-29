//! Signed deployment sockets, crash recovery and live SPACE contracts.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::session::{ClientKind, Control, Open};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{
    Covered, Delegation, DelegationId, Kind, MlDsa65Did, Scope, Target,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::directory::sharded_path;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::{CreationPolicy, Directory},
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

#[tokio::test]
async fn t_call_11_restore_replays_authority_and_receipts_without_another_ingress() {
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (owner, target) = setup(&server).await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let backup = temp.path().join("backup");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    {
        // A historical backup can contain more scan pages than one
        // secure-delete transaction is allowed to dirty on first wake.
        let legacy = rusqlite::Connection::open(&backup).unwrap();
        let pages = || {
            legacy
                .query_row("PRAGMA page_count", [], |r| r.get::<_, i32>(0))
                .unwrap()
        };
        let before = pages();
        legacy
            .execute_batch(
                "CREATE TABLE issue_scans(principal BLOB, instance BLOB, source INTEGER,
              PRIMARY KEY(principal, instance, source));
             WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<30000)
             INSERT INTO issue_scans SELECT zeroblob(32),zeroblob(32),i FROM ids;",
            )
            .unwrap();
        assert!(pages() - before > commonfabric_core_store::binding::WAL_BATCH_FRAMES);
    }
    let grant = event(
        target,
        2,
        SpaceVerbId::Grant,
        SpaceVerb::Grant(person(2), Role::Reader).arguments(),
        None,
    );
    let mut client = signed_client(&server, temp.path()).await;
    let address = commonfabric_core_client::parse_lenient(
        &format!("cf://{}/{}/~space/grant", server.addr, did(&target.0)),
        None,
    )
    .unwrap();
    let result = client
        .call_reviewed(
            &address,
            serde_json::json!({"subject":hex::encode(id(2)),"role":Role::Reader as u8}),
            [2; 32],
            ReviewSurface::Native,
            &mut |_| {
                let count: i64 = rusqlite::Connection::open(&db)?.query_row(
                    "SELECT count(*) FROM review_nonces",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(count, 0);
                Ok(true)
            },
        )
        .await
        .unwrap();
    assert_eq!(result.json["status"], "committed");
    drop(client);
    let query = OutcomeQuery {
        request_id: 5,
        space_id: target.0,
        target: grant.outcome_target().unwrap(),
        client_event_id: [2; 32],
    };
    drop(owner);
    server.stop().await;
    let path = sharded_path(&root.join("restore"), target.0);
    // Simulate losing the directory retry sync while retaining the space transaction.
    rusqlite::Connection::open(path.with_extension("entries"))
        .unwrap()
        .execute("DELETE FROM retries", [])
        .unwrap();
    let server = Server::start(temp.path(), 99).await;
    let mut reader = server.connect(2).await;
    subscribe(&mut reader, target, 2).await;
    drop(reader);
    server.stop().await;
    let entries = path.with_extension("entries");
    let retries: i64 = rusqlite::Connection::open(&entries)
        .unwrap()
        .query_row("SELECT count(*) FROM retries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(retries, 1);
    // Simulate loss of the active database after the repair. All authority
    // and retry records must now come from the directory and the old backup.
    for ext in ["sqlite", "sqlite-wal", "sqlite-shm"] {
        let file = db.with_extension(ext);
        if file.exists() {
            fs::rename(&file, temp.path().join("lost").with_extension(ext)).unwrap()
        }
    }
    let generation = Directory::restore_backup(&root, target.0, &backup, false).unwrap();
    let server = Server::start(temp.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut reader = server.connect(2).await;
    subscribe(&mut reader, target, 2).await;
    assert!(
        !rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='issue_scans')",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
    );
    let result = Settled::decode(&exchange(&mut owner, query.encode().unwrap()).await).unwrap();
    assert!(
        matches!(result.state,SettledState::Found(ref receipt) if receipt.generation==generation),
        "{result:?}"
    );
    let miss = OutcomeQuery {
        client_event_id: [7; 32],
        ..query.clone()
    };
    let response = Settled::decode(&exchange(&mut owner, miss.encode().unwrap()).await).unwrap();
    assert!(
        matches!(response.state,SettledState::NotRecordedWithRestore{restore,..} if restore.generation==generation && restore.journal_gap_gen.is_none()),
        "{response:?}"
    );
    let consumed: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM review_nonces WHERE consumed IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(consumed, 1);
    let bound = || {
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row("SELECT v FROM meta WHERE k='ingress_bound'", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .unwrap()
    };
    let before = bound();
    let journal_before = fs::read(&entries).unwrap();
    let checkpoint_before = fs::read(&path).unwrap();
    assert!(matches!(
        invoke(&mut owner, grant).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    assert_eq!(before, bound());
    assert_eq!(journal_before, fs::read(&entries).unwrap());
    assert_eq!(checkpoint_before, fs::read(&path).unwrap());
    drop((reader, owner));
    server.stop().await;
    fs::remove_file(&path).unwrap();
    assert!(Directory::restore_backup(&root, target.0, &backup, false).is_err());
    let gap = Directory::restore_backup(&root, target.0, &backup, true).unwrap();
    assert!(gap > generation);
    let later = Directory::restore_backup(&root, target.0, &backup, false).unwrap();
    assert!(later > gap);
    let server = Server::start(temp.path(), 99).await;
    let mut owner = server.connect(1).await;
    let first = SubscribeMessage {
        space: target.0.to_vec(),
        instance: target.1.to_vec(),
        sub_id: 18,
        request_id: 42,
        view: 1,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    }
    .encode_read(&ReadOptions {
        once: true,
        ..Default::default()
    })
    .unwrap();
    let (_, standard) =
        ServerMessage::decode_restore(&exchange(&mut owner, first.clone()).await).unwrap();
    assert_eq!(standard.journal_gap_gen, None);
    let (mut owner, _) = open_features(
        server.addr,
        1,
        vec![],
        None,
        vec![],
        vec!["base".into(), "restore-gap".into()],
    )
    .await;
    let (_, restore) = ServerMessage::decode_restore(&exchange(&mut owner, first).await).unwrap();
    assert_eq!(
        (restore.generation, restore.journal_gap_gen),
        (later, Some(gap))
    );
    let missing = OutcomeQuery {
        client_event_id: [4; 32],
        ..query
    };
    let result = Settled::decode(&exchange(&mut owner, missing.encode().unwrap()).await).unwrap();
    assert!(
        matches!(result.state,SettledState::NotRecordedWithRestore{restore,..} if restore.generation==later && restore.journal_gap_gen==Some(gap)),
        "{result:?}"
    );
    drop(owner);
    server.stop().await;
}

#[tokio::test]
async fn t_conn_6_stale_journal_requires_explicit_gap() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let journal = sharded_path(&root.join("restore"), target.0);
    let old = fs::read(&journal).unwrap();
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    drop(owner);
    server.stop().await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let backup = temp.path().join("backup");
    rusqlite::Connection::open(db)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    fs::write(journal, old).unwrap();
    assert!(Directory::restore_backup(&root, target.0, &backup, false).is_err());
    Directory::restore_backup(&root, target.0, &backup, true).unwrap();
}

#[tokio::test]
async fn stale_entries_with_current_checkpoint_requires_gap() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let backup = temp.path().join("backup");
    let journal = sharded_path(&root.join("restore"), target.0);
    let sidecar = journal.with_extension("entries");
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let old = fs::read(&sidecar).unwrap();
    commit(
        &mut owner,
        target,
        2,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    drop(owner);
    server.stop().await;
    let conn = rusqlite::Connection::open(&sidecar).unwrap();
    assert_eq!(
        conn.execute(
            "DELETE FROM retries WHERE ingress=(SELECT min(ingress) FROM retries)",
            []
        )
        .unwrap(),
        1
    );
    drop(conn);
    assert!(Directory::restore_backup(&root, target.0, &backup, false).is_err());
    fs::write(sidecar, old).unwrap();
    assert!(Directory::restore_backup(&root, target.0, &backup, false).is_err());
    let generation = Directory::restore_backup(&root, target.0, &backup, true).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(journal).unwrap()).unwrap();
    assert_eq!(json["journal_gap_gen"], generation);
}

#[tokio::test]
async fn effect_dispatch_retains_direct_and_prior_rule_origins() {
    check_rule_origins(false, Files::Kept).await;
}

/// The active space holds the only record of the request that left. The backup
/// shows it as waiting.
#[tokio::test]
async fn a_restore_takes_attempts_from_the_active_space_when_the_journal_lacks_them() {
    for files in [Files::Older, Files::Lost] {
        check_rule_origins(false, files).await;
    }
}

#[tokio::test]
async fn budget_deferred_issue_retains_its_origin_after_scan_retention() {
    check_rule_origins(true, Files::Kept).await;
}

/// What a restore finds of the two files of the journal.
#[derive(PartialEq)]
enum Files {
    Kept,
    Older,
    Lost,
}

async fn check_rule_origins(deferred: bool, files: Files) {
    use commonfabric_core_server::connectors::OutboxDispatcher;
    use commonfabric_core_store::{
        binding::Store,
        events::{Admission, EventAdmission, EventTarget},
        outbox::{Binding, Outbox},
    };
    use rusqlite::{Connection, params};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    drop(owner);
    server.stop().await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let journal = sharded_path(&root.join("restore"), target.0);
    let sidecar = journal.with_extension("entries");
    let backup = temp.path().join("backup");
    let open = || OutboxDispatcher::open(Store::open(&db).unwrap(), Default::default()).unwrap();
    drop(open());
    let conn = Connection::open(&db).unwrap();
    conn.execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let before = (fs::read(&journal).unwrap(), fs::read(&sidecar).unwrap());
    let site = EventTarget {
        instance: [22; 32],
        handler: 9,
        owning_row: None,
    };
    let actor = id(1);
    let writer = if deferred { id(2) } else { actor };
    let request = [8u8; 32];
    let marker = [6u8; 32];
    // Model sequencer rows at the durable boundary. The triggering session
    // invocation and the rule's later effect are in distinct batches.
    for (ingress, batch) in [(101, 41), (102, 42)] {
        let receipt = call::Outcome {
            event: Some(vec![ingress; 32]),
            request: None,
            generation: 0,
            not_kept: vec![],
            observation: None,
            disposition: call::Disposition::Committed {
                positions: call::Positions {
                    space: batch,
                    user: None,
                },
                result: call::Shown::Withheld,
                minted: vec![],
            },
        };
        let outcome = commonfabric_core_store::log::EventOutcome::Invocation {
            applied: true,
            receipt: Box::new(receipt),
        }
        .encode()
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES(?,?,?,?,?,?)",
            params![ingress, actor, site.encode(), [ingress; 32], batch, outcome],
        )
        .unwrap();
    }
    assert_eq!(
        before,
        (fs::read(&journal).unwrap(), fs::read(&sidecar).unwrap())
    );
    let rule = EventTarget {
        owning_row: Some(marker),
        ..site
    };
    conn.execute(
        "INSERT INTO events(ingress,principal,target,batch) VALUES(103,?,?,41)",
        params![
            actor,
            EventTarget {
                handler: if deferred { u32::MAX - 4 } else { rule.handler },
                ..rule
            }
            .encode()
        ],
    )
    .unwrap();
    // Retention can trim the source before the rule runs.
    conn.execute("DELETE FROM events WHERE ingress=101", [])
        .unwrap();
    if deferred {
        conn.execute(
            "INSERT INTO issue_sources(target,source) VALUES(?,41)",
            [rule.encode()],
        )
        .unwrap();
        conn.execute(
            "UPDATE events SET outcome=? WHERE ingress=103",
            [b"delivered"],
        )
        .unwrap();
        conn.execute("DELETE FROM events WHERE ingress=103", [])
            .unwrap();
        // A different writer encounters the per-space marker in the next interval.
        conn.execute(
            "INSERT INTO events SELECT 104,?,?,?,batch,outcome FROM events WHERE ingress=102",
            params![writer, rule.encode(), marker],
        )
        .unwrap();
    } else {
        conn.execute("UPDATE events SET batch=42,outcome=(SELECT outcome FROM events WHERE ingress=102) WHERE ingress=103",[]).unwrap();
    }
    let binding = Binding {
        idempotent: false,
        response_label: Default::default(),
        instance: site.instance,
        handler: 9,
        owning_row: None,
    };
    conn.execute("INSERT INTO outbox(idempotency_key,batch,sink,payload,digest,label,principal,expires_at_ms,enqueued_at_ms,repeatable,binding) VALUES(?,42,?,?,?,?,?,?,1,0,?)",params![request,[3u8;32],vec![1u8],commonfabric_core_identity::sha256(&[1]),0,writer,999999,rmp_serde::to_vec_named(&binding).unwrap()]).unwrap();
    // The dispatcher has only the request's captured origins at reservation.
    conn.execute("DELETE FROM events WHERE ingress=102", [])
        .unwrap();
    let waiting = temp.path().join("waiting");
    conn.execute("VACUUM INTO ?", [waiting.to_str().unwrap()])
        .unwrap();
    drop(conn);
    let mut outbox = Outbox::open(
        EventAdmission::open(Store::open(&db).unwrap(), Default::default(), 0, |_| Ok(())).unwrap(),
    )
    .unwrap();
    outbox
        .reserve(&outbox.request(request).unwrap().unwrap(), 1)
        .unwrap();
    drop(outbox);
    drop(open());
    match files {
        Files::Kept => (),
        Files::Older => {
            fs::write(&journal, before.0).unwrap();
            fs::write(&sidecar, before.1).unwrap();
        }
        Files::Lost => {
            fs::remove_file(&journal).unwrap();
            fs::remove_file(&sidecar).unwrap();
        }
    }
    let backup = if files == Files::Kept {
        backup
    } else {
        waiting
    };
    Directory::restore_backup(&root, target.0, &backup, files == Files::Lost).unwrap();
    let dispatcher = open();
    assert!(dispatcher.outbox().ready().unwrap().is_empty());
    let mut admission =
        EventAdmission::open(dispatcher.into_store(), Default::default(), 0, |_| Ok(())).unwrap();
    for ingress in [102u8, 101] {
        let decision = admission
            .admit(PrincipalId(actor), site, Some(vec![ingress; 32]), 1, 1)
            .unwrap();
        assert!(
            matches!(decision,Admission::Redelivery{ingress:n,..} if n==u64::from(ingress)),
            "{ingress}"
        );
    }
}

async fn fork_branch(owner: &mut Socket, target: Space, batch: u64) -> u64 {
    use call::Value;
    use commonfabric_core_abi::space::arguments;
    let fork = invoke(
        owner,
        event(
            target,
            32,
            SpaceVerbId::Branch,
            arguments(&[(1, Value::Bytes(batch.to_le_bytes().to_vec()))].into()).unwrap(),
            None,
        ),
    )
    .await;
    let Outcome::Receipt(receipt) = &fork.replies[0].kind else {
        panic!("{fork:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(Value::Bytes(branch)),
        ..
    } = &receipt.disposition
    else {
        panic!("{receipt:?}")
    };
    u64::from_le_bytes(branch.as_slice().try_into().unwrap())
}

async fn restore_with_branch() -> (tempfile::TempDir, Space, u64) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    fork_branch(&mut owner, target, 0).await;
    // Checkpoint the restore journal after the fork.
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    drop(owner);
    server.stop().await;

    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let backup = temp.path().join("backup");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let generation = Directory::restore_backup(&root, target.0, &backup, false).unwrap();
    (temp, target, generation)
}

#[tokio::test]
async fn unrelated_outcome_misses_after_restoring_a_backup_with_a_branch() {
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled};
    let (temp, target, generation) = restore_with_branch().await;
    let server = Server::start(temp.path(), 99).await;
    let mut owner = server.connect(1).await;
    let query = OutcomeQuery {
        request_id: 5,
        space_id: target.0,
        target: EventMessage::target_for([42; 32], 1, None),
        client_event_id: [7; 32],
    };
    let response = Settled::decode(&exchange(&mut owner, query.encode().unwrap()).await)
        .expect("Expected a settled outcome for the unrelated query");
    assert!(
        matches!(response.state, SettledState::NotRecordedWithRestore { restore, .. }
            if restore.generation == generation && restore.journal_gap_gen.is_none()),
        "{response:?}"
    );
    drop(owner);
    server.stop().await;
}

#[tokio::test]
async fn aged_restore_with_a_branch_allows_space_outcome_misses_and_writes() {
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled};
    use commonfabric_core_store::log::BatchRecord;

    let (temp, target, generation) = restore_with_branch().await;
    let db = sharded_path(&temp.path().join("directory/data"), target.0).join("space.sqlite");
    {
        // Age the floor but keep its admission fresh so both requests check pins.
        let conn = rusqlite::Connection::open(db).unwrap();
        let bytes: Vec<u8> = conn
            .query_row("SELECT record FROM batch_log WHERE batch = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        let mut batch = BatchRecord::decode(&bytes).unwrap();
        batch.header.coarse_time_ms = 0;
        conn.execute(
            "UPDATE batch_log SET record = ? WHERE batch = 1",
            [batch.encode().unwrap()],
        )
        .unwrap();
    }
    let server = Server::start(temp.path(), 99).await;
    let mut owner = server.connect(1).await;
    let query = OutcomeQuery {
        request_id: 5,
        space_id: target.0,
        target: EventMessage::target_for(target.1, SpaceVerbId::Grant as u32, None),
        client_event_id: [7; 32],
    };
    let response = Settled::decode(&exchange(&mut owner, query.encode().unwrap()).await).unwrap();
    assert!(
        matches!(response.state, SettledState::NotRecordedWithRestore { restore, .. }
            if restore.generation == generation && restore.journal_gap_gen.is_none()),
        "{response:?}"
    );
    commit(
        &mut owner,
        target,
        8,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    drop(owner);
    server.stop().await;
}

#[tokio::test]
async fn save_recovery_returns_the_install_and_ordinary_batches_leave_the_journal_unchanged() {
    use commonfabric_core_client::{Condition, Save, SourceBundle, parse_lenient};
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let address = parse_lenient(&format!("cf://{}/{}", server.addr, did(&target.0)), None).unwrap();
    let mut client = signed_client(&server, temp.path()).await;

    let path = sharded_path(&temp.path().join("directory/restore"), target.0);
    let snapshot = || {
        (
            fs::read(&path).unwrap(),
            fs::read(path.with_extension("entries")).unwrap(),
        )
    };

    let source = r#"
import {pattern, handler, type PatternState, type Default} from '@commonfabric/pattern-language';
type State = {value: Default<number, 0>};
const increment = handler<void, State>((_, s) => {
  s.value = s.value + 1;
  return s.value;
});
export const Counter = pattern((s: PatternState<State>) => ({increment: increment(s), value: s.value}));
"#;
    let result = client
        .send_save(
            &address,
            Save {
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source.into())].into(),
                    lock: None,
                },
                condition: Condition::First,
                check: false,
                update_lock: false,
                edits: vec![],
                event_id: [8; 32],
            },
        )
        .await
        .unwrap();
    assert_eq!(result["status"], "committed", "{result}");
    let mut next = signed_client(&server, temp.path()).await;
    let found = next.replay([8; 32]).await.unwrap();
    assert_eq!(found["status"], "committed", "{found}");
    assert_eq!(found["result"], result["plan_hash"]);
    for field in [
        "lock",
        "lineage",
        "revision",
        "bundle_id",
        "plan_hash",
        "sub_plans",
    ] {
        assert_eq!(found[field], result[field], "{field}");
    }
    use call::Value;
    use commonfabric_core_abi::space::arguments;
    let branch = fork_branch(&mut owner, target, 1).await;
    let mut private = connect_client(&server, temp.path(), 1, Some(branch), vec![]).await;
    let installed = private
        .send_save(
            &address,
            Save {
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source.into())].into(),
                    lock: Some(result["lock"].as_str().unwrap().as_bytes().to_vec()),
                },
                condition: Condition::Revision(1),
                check: false,
                update_lock: false,
                edits: vec![],
                event_id: [9; 32],
            },
        )
        .await
        .unwrap();
    assert_eq!(installed["revision"], 2, "{installed}");
    drop(private);
    let recovered = next.outcome([9; 32]).await.unwrap();
    for field in [
        "status",
        "revision",
        "lock",
        "lineage",
        "bundle_id",
        "plan_hash",
    ] {
        assert_eq!(recovered[field], installed[field], "{field}");
    }
    let lineage = hex::decode(result["lineage"].as_str().unwrap()).unwrap();
    let args = arguments(
        &[
            (1, Value::Bytes(lineage)),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(
        &mut owner,
        event(target, 10, SpaceVerbId::Instantiate, args, None),
    )
    .await;
    let Outcome::Receipt(receipt) = &created.replies[0].kind else {
        panic!("{created:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(instance),
        ..
    } = &receipt.disposition
    else {
        panic!("{receipt:?}")
    };
    use commonfabric_core_abi::describe::{Describe, Described};
    let Value::Bytes(instance) = instance else {
        panic!("{instance:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 12,
    };
    let desc = Described::decode(&exchange(&mut owner, describe.encode().unwrap()).await).unwrap();
    let handler = desc
        .exports
        .iter()
        .find(|e| e.name == "increment")
        .unwrap()
        .id;
    let increment = |id| {
        let mut m = event(app, id, SpaceVerbId::Leave, vec![0; 4], None);
        m.handler = handler;
        m.plan = Some(desc.plan_hash.0);
        m
    };
    // The first application event reserves an ingress block. The second
    // changes rows within that block and has no directory work to do.
    let first = invoke(&mut owner, increment(11)).await;
    assert!(
        matches!(first.outcomes[0].kind, Outcome::Committed { .. }),
        "{first:?}"
    );
    let before = snapshot();
    let second = invoke(&mut owner, increment(12)).await;
    assert!(
        matches!(second.outcomes[0].kind, Outcome::Committed { .. }),
        "{second:?}"
    );
    assert!(snapshot() == before);
    // Lose the immediate send. A reconnect looks up the short retry key,
    // then routes the receipt of the replay to this setter.
    let created = commonfabric_core_client::now();
    let pending = || {
        let mut setter = commonfabric_core_client::burst::Setter::for_client(
            &client,
            &address,
            commonfabric_core_protocol::interaction::Target {
                instance: app.1,
                handler,
                owning_row: None,
            },
            desc.plan_hash.0,
        )
        .unwrap();
        setter
            .edit(&key(1), created, [55; 16], 1, 1, vec![0; 4])
            .unwrap();
        setter.disconnect();
        setter
    };
    let mut setter = pending();
    let result = setter
        .recover_on(&mut next, &address)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result["status"], "committed", "{result}");
    assert!(setter.pending().is_empty());
    // An identical pending edit with a lost acknowledgement finds that receipt.
    let mut lost_ack = pending();
    let found = lost_ack
        .recover_on(&mut next, &address)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found["status"], "committed", "{found}");
    assert_eq!(found["position"], result["position"]);
    assert!(found["outcome_target"].is_string());
    assert!(lost_ack.pending().is_empty());
    // A later edit that names one that never arrived waits for it, also when it
    // is sent again. Once the earlier one is settled, it runs.
    let (missing, later) = ([56; 16], [57; 16]);
    let two = || {
        let mut setter = pending();
        setter.settled([55; 16]);
        setter
            .edit(&key(1), created + 200, missing, 1, 1, vec![0; 4])
            .unwrap();
        setter
            .edit(&key(1), created + 200, later, 2, 2, vec![0; 4])
            .unwrap();
        setter.disconnect();
        assert_eq!(setter.pending().len(), 2);
        setter
    };
    let mut skipped = two();
    skipped.settled(missing);
    for _ in 0..3 {
        let held = skipped.recover_on(&mut next, &address).await.unwrap();
        assert_eq!(held.unwrap()["status"], "busy");
        assert_eq!(skipped.pending().len(), 1);
    }
    let mut both = two();
    for _ in 0..2 {
        let ran = both.recover_on(&mut next, &address).await.unwrap();
        assert_eq!(ran.unwrap()["status"], "committed");
    }
    let found = skipped.recover_on(&mut next, &address).await.unwrap();
    assert_eq!(found.unwrap()["status"], "committed");
    drop((client, next, owner));
    server.stop().await;
}

async fn invite_nonmember(server: &Server) -> (commonfabric_core_client::Address, [u8; 16]) {
    use commonfabric_core_client::{Entity, at, parse_lenient};
    let (mut owner, target) = setup(server).await;
    let invitation = [7; 16];
    let gift = SpaceVerb::Invite(core::Invite {
        id: invitation,
        role: Role::Reader,
        addressee: Some(PrincipalId(id(3))),
        max_uses: 1,
        expires_at_ms: now() as i64 + 50000,
        note: "Join",
        space_name: None,
        inviter_name: None,
        secret: None,
    });
    let mut offer = signed(&mut owner, target, 1, gift, 1).await;
    offer.arguments = commonfabric_core_abi::space::invitation_arguments(gift).unwrap();
    assert!(matches!(
        invoke(&mut owner, offer).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let base = parse_lenient(&format!("cf://{}/{}", server.addr, did(&target.0)), None).unwrap();
    let address = at(&base, Entity::Row(target.1), vec![]).unwrap();
    (address, invitation)
}

#[tokio::test]
async fn nonmember_redeems_from_a_canonical_address_without_interface_access() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (address, invitation) = invite_nonmember(&server).await;
    let mut guest = connect_client(&server, temp.path(), 3, None, vec![]).await;
    let receipt = guest
        .redeem(&address, invitation, None, [2; 32])
        .await
        .unwrap();
    assert_eq!(receipt["status"], "committed", "{receipt}");
    drop(guest);
    server.stop().await;
}

#[tokio::test]
async fn delegated_device_redeems_only_with_personal_authority_and_scope() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (address, invitation) = invite_nonmember(&server).await;
    let start = now() / 1000 * 1000;
    let link = |kind, scope| {
        Delegation::issue(
            &key(3),
            key(4).did().clone(),
            Some(key(99).did().clone()),
            kind,
            scope,
            start,
            Some(start + 55000),
        )
        .unwrap()
    };
    for denied in [
        link(Kind::ActsFor, Scope::ALL),
        link(
            Kind::Represents,
            Scope {
                reads: Some(vec![]),
                ..Scope::ALL
            },
        ),
        link(
            Kind::Represents,
            Scope {
                verbs: Covered::Only(vec![]),
                ..Scope::ALL
            },
        ),
        link(
            Kind::Represents,
            Scope {
                spaces: Covered::Only(vec![key(11).did().clone()]),
                ..Scope::ALL
            },
        ),
    ] {
        let mut client = connect_client(&server, temp.path(), 4, None, vec![denied]).await;
        let error = client
            .redeem_labeled(&address, invitation, None, [2; 32])
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Unavailable space key");
    }
    let device = link(Kind::Represents, Scope::ALL);
    let mut guest = connect_client(&server, temp.path(), 4, None, vec![device]).await;
    let receipt = guest
        .redeem_labeled(&address, invitation, None, [2; 32])
        .await
        .unwrap();
    assert_eq!(receipt.json["status"], "committed", "{receipt:?}");
    drop(guest);
    server.stop().await;
}

async fn signed_client(server: &Server, path: &Path) -> commonfabric_core_client::Client {
    connect_client(server, path, 1, None, vec![]).await
}

async fn connect_client(
    server: &Server,
    path: &Path,
    signer: u8,
    branch: Option<u64>,
    chain: Vec<Delegation>,
) -> commonfabric_core_client::Client {
    use commonfabric_core_client::{Client, Credentials, Journal};
    Client::connect(
        &format!("ws://{}", server.addr),
        Arc::new(Credentials {
            signer: key(signer),
            chain,
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(path.join("client")),
        branch,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn unclean_stream_cannot_certify_a_purged_retry_after_journal_rollback() -> HostResult<()> {
    use rusqlite::Connection;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let journal = sharded_path(&root.join("restore"), target.0);
    let backup = temp.path().join("backup");
    Connection::open(&db)?.execute("VACUUM INTO ?", [backup.to_str().unwrap()])?;
    let mut reader = server.connect(2).await;
    commit(&mut reader, target, 55, SpaceVerb::Leave).await;
    let interrupted = fs::read(&journal)?;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&interrupted)?["streaming"],
        true
    );
    drop((owner, reader));
    server.stop().await;
    fs::write(&journal, interrupted)?;
    let log = Connection::open(journal.with_extension("entries"))?;
    let key = [55u8; 32];
    log.execute(
        "DELETE FROM lookup_keys WHERE ingress IN (SELECT ingress FROM retries WHERE retry_key=?)",
        [key],
    )?;
    assert_eq!(
        log.execute("DELETE FROM retries WHERE retry_key=?", [key])?,
        1
    );
    drop(log);
    assert_eq!(
        Connection::open(&db)?.execute("DELETE FROM events WHERE retry_key=?", [key])?,
        1
    );
    let error = Directory::restore_backup(&root, target.0, &backup, false).unwrap_err();
    assert_eq!(error.to_string(), "Stale restore journal");
    let generation = Directory::restore_backup(&root, target.0, &backup, true)?;
    let state = serde_json::from_slice::<serde_json::Value>(&fs::read(journal)?)?;
    assert_eq!(state["journal_gap_gen"], generation);
    Ok(())
}

#[tokio::test]
async fn failed_stream_append_cannot_certify_a_backup_after_writer_drop() -> HostResult<()> {
    use rusqlite::Connection;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let journal = sharded_path(&root.join("restore"), target.0);
    let backup = temp.path().join("backup");
    Connection::open(&db)?.execute("VACUUM INTO ?", [backup.to_str().unwrap()])?;
    Connection::open(journal.with_extension("entries"))?.execute_batch(
        "CREATE TRIGGER fail_append BEFORE INSERT ON retries BEGIN
         SELECT RAISE(ABORT,'injected append failure'); END;",
    )?;
    let mut reader = server.connect(2).await;
    let leave = signed(&mut reader, target, 55, SpaceVerb::Leave, 2).await;
    reader
        .send(Message::Binary(
            ClientMessage::Event(leave).encode()?.into(),
        ))
        .await?;
    let _ = timeout(LIMIT, reader.next()).await?;
    drop((owner, reader));
    server.stop().await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&journal)?)?["streaming"],
        true
    );
    assert_eq!(
        Connection::open(&db)?.query_row(
            "SELECT count(*) FROM events WHERE retry_key=?",
            [[55u8; 32]],
            |r| r.get::<_, u64>(0)
        )?,
        1
    );
    for ext in ["sqlite", "sqlite-wal", "sqlite-shm"] {
        let file = db.with_extension(ext);
        if file.exists() {
            fs::rename(file, temp.path().join("lost").with_extension(ext))?;
        }
    }
    let error = Directory::restore_backup(&root, target.0, &backup, false).unwrap_err();
    assert_eq!(error.to_string(), "Stale restore journal");
    Ok(())
}

#[tokio::test]
async fn lost_admin_claim_with_receipt_requires_gap() -> HostResult<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let backup = temp.path().join("backup");
    rusqlite::Connection::open(&db)?.execute("VACUUM INTO ?", [backup.to_str().unwrap()])?;
    commit(
        &mut owner,
        target,
        61,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    drop(owner);
    server.stop().await;
    let journal = sharded_path(&root.join("restore"), target.0);
    let log = rusqlite::Connection::open(journal.with_extension("entries"))?;
    assert_eq!(log.execute("DELETE FROM consumed", [])?, 1);
    assert_eq!(
        log.query_row(
            "SELECT count(*) FROM retries WHERE retry_key=?",
            [[61u8; 32]],
            |r| r.get::<_, usize>(0)
        )?,
        1
    );
    drop(log);
    assert_eq!(
        Directory::restore_backup(&root, target.0, &backup, false)
            .unwrap_err()
            .to_string(),
        "Stale restore journal"
    );
    Directory::restore_backup(&root, target.0, &backup, true)?;
    Ok(())
}

#[tokio::test]
async fn missing_initial_marker_prevents_the_space_commit() -> HostResult<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = signed(
        &mut owner,
        target,
        61,
        SpaceVerb::Grant(person(2), Role::Reader),
        1,
    )
    .await;
    let journal = sharded_path(&root.join("restore"), target.0);
    let saved = temp.path().join("saved");
    fs::rename(&journal, &saved)?;
    fs::create_dir(&journal)?;
    owner
        .send(Message::Binary(
            ClientMessage::Event(grant).encode()?.into(),
        ))
        .await?;
    let _ = timeout(LIMIT, owner.next()).await?;
    drop(owner);
    fs::remove_dir(&journal)?;
    fs::rename(saved, journal)?;
    server.stop().await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    assert_eq!(
        rusqlite::Connection::open(db)?.query_row(
            "SELECT count(*) FROM events WHERE retry_key=?",
            [[61u8; 32]],
            |r| r.get::<_, usize>(0)
        )?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn failed_admin_capture_after_streaming_leave_stays_incomplete() -> HostResult<()> {
    failed_admin_write(false).await
}

#[tokio::test]
async fn failed_final_checkpoint_after_capture_stays_incomplete() -> HostResult<()> {
    failed_admin_write(true).await
}

async fn failed_admin_write(checkpoint: bool) -> HostResult<()> {
    use rusqlite::Connection;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let journal = sharded_path(&root.join("restore"), target.0);
    let backup = temp.path().join("backup");
    Connection::open(&db)?.execute("VACUUM INTO ?", [backup.to_str().unwrap()])?;
    let mut reader = server.connect(2).await;
    commit(&mut reader, target, 55, SpaceVerb::Leave).await;
    Connection::open(journal.with_extension("entries"))?.execute_batch(if checkpoint {
        "CREATE TRIGGER fail_checkpoint BEFORE INSERT ON bounds
             WHEN EXISTS(SELECT 1 FROM statements WHERE kind='revocations')
             BEGIN SELECT RAISE(ABORT,'injected checkpoint failure'); END;"
    } else {
        "CREATE TRIGGER fail_revoke BEFORE INSERT ON statements WHEN NEW.kind='revocations' BEGIN
         SELECT RAISE(ABORT,'injected revocation failure'); END;"
    })?;
    let revocation = commonfabric_core_identity::Revocation::sign(
        &key(1),
        key(1).did().clone(),
        Target::Delegate(key(3).did().clone()),
    )?;
    let args = commonfabric_core_abi::space::arguments(
        &[(1, call::Value::Bytes(revocation.encode()?))].into(),
    )
    .unwrap();
    let revoke = event(target, 62, SpaceVerbId::RevokeDelegation, args, None);
    owner
        .send(Message::Binary(
            ClientMessage::Event(revoke).encode()?.into(),
        ))
        .await?;
    let _ = timeout(LIMIT, owner.next()).await?;
    drop((owner, reader));
    server.stop().await;
    assert_eq!(
        Connection::open(journal.with_extension("entries"))?.query_row(
            "SELECT count(*) FROM statements WHERE kind='revocations'",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        usize::from(checkpoint)
    );
    assert_eq!(
        Connection::open(&db)?.query_row("SELECT count(*) FROM revocations", [], |r| r
            .get::<_, usize>(0))?,
        1
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(journal)?)?["streaming"],
        true
    );
    assert_eq!(
        Directory::restore_backup(&root, target.0, &backup, false)
            .unwrap_err()
            .to_string(),
        "Stale restore journal"
    );
    Ok(())
}
