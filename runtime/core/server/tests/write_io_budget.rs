//! Measures SERVER-48 persistence before a signed invocation returns.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/client_server.rs"]
mod client_server;
use client_server::{Server, key};
use commonfabric_core_client::{Entity, Journal, at, parse_lenient, space};
use commonfabric_core_exec::space_instance::{ReviewSurface, Role};
use commonfabric_core_server::{HostResult, directory::sharded_path};
use commonfabric_core_store::binding::{observe_process_io, process_io};
use serde_json::json;

// Process-wide VFS counters require a dedicated integration test binary.
#[tokio::test]
async fn signed_grant_syncs_the_reservation_and_the_review_before_reply() -> HostResult<()> {
    observe_process_io()?;
    let dir = tempfile::tempdir()?;
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("client")), 1).await;
    let created = client.create(false, None, [1; 32]).await?;
    let base = parse_lenient(created["address"].as_str().unwrap(), None)?;
    let grant = at(&base, Entity::SpaceInstance, vec!["grant".into()])?;
    let journal = sharded_path(&dir.path().join("spaces/restore"), space(&base)?);
    let before = process_io().entry_syncs;
    let reply = client
        .call_reviewed(
            &grant,
            json!({"subject":hex::encode(key(2).did().digest()),"role":Role::Reader as u8}),
            [2; 32],
            ReviewSurface::Native,
            &mut |_| Ok(true),
        )
        .await?;
    assert_eq!(reply.json["status"], "committed");
    // These are successful main-file syncs on the independent restore
    // database. Neither space WAL syncs nor rollback journal syncs qualify.
    assert!(process_io().entry_syncs - before >= 2);
    let log = rusqlite::Connection::open_with_flags(
        journal.with_extension("entries"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let (bound, ingress, consumed): (u64, u64, u64) = log.query_row(
        "SELECT (SELECT max(bound) FROM bounds), ingress,
         (SELECT count(*) FROM consumed WHERE consumed IS NOT NULL)
         FROM retries WHERE retry_key=?",
        [[2u8; 32]],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert!(bound >= ingress && ingress > 0);
    assert_eq!(consumed, 1);
    drop((log, client));
    server.stop().await;
    Ok(())
}
