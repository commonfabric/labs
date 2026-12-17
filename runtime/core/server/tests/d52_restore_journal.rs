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
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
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

#[tokio::test]
async fn t_call_11_restore_replays_authority_and_receipts_without_another_ingress() {
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("directory");
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let db = sharded_path(&root.join("data"), target.0).join("space.sqlite");
    let backup = temp.path().join("backup");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    let grant = signed(
        &mut owner,
        target,
        2,
        SpaceVerb::Grant(person(2), Role::Reader),
        1,
    )
    .await;
    let frame = invoke(&mut owner, grant.clone()).await;
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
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
