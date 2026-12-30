//! A device needs a delegation that the server can verify at the home space.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use commonfabric_core_identity::{
    Delegation, Kind as LinkKind, Revocation, Scope as LinkScope, Target,
};
use std::sync::Arc;

#[path = "support/client_server.rs"]
mod client_server;

#[tokio::test]
async fn regression_foreign_delegation_needs_verified_revocations() {
    use client_server::{Server, credentials, key};
    use commonfabric_core_client::{Entity, Failure, Journal, at};
    let dir = tempfile::tempdir().unwrap();
    let a = Server::start(&dir.path().join("a"), None, 99).await;
    let b = Server::start(&dir.path().join("b"), None, 99).await;
    let mut home = a.connect(Journal(dir.path().join("ada-a")), 1).await;
    let mut remote = b.connect(Journal(dir.path().join("ada-b")), 1).await;
    assert_eq!(
        home.create(true, None, [1; 32]).await.unwrap()["status"],
        "committed"
    );
    assert_eq!(
        remote.create(false, None, [1; 32]).await.unwrap()["status"],
        "committed"
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        LinkKind::Represents,
        LinkScope::ALL,
        now,
        Some(now + 120_000),
    )
    .unwrap();
    let proof = Revocation::sign(&key(1), key(1).did().clone(), Target::Id(link.id)).unwrap();
    let mut device = credentials(2, 99);
    Arc::get_mut(&mut device).unwrap().chain.push(link);
    let refused = async |server: &commonfabric_core_client::Client| {
        let Err(error) = server.open_further_session(device.clone()).await else {
            panic!("accepted a device without verified authority")
        };
        assert_eq!(
            error.downcast::<Failure>().unwrap().0["reason"],
            "authentication"
        );
    };
    // B cannot verify revocations at A, even before the revocation.
    refused(&remote).await;
    let _local = home.open_further_session(device.clone()).await.unwrap();
    let revoke = at(
        &home.home_address().unwrap(),
        Entity::SpaceInstance,
        vec!["revoke-delegation".into()],
    )
    .unwrap();
    let reply = home
        .call(
            &revoke,
            serde_json::json!({"revocation": hex::encode(proof.encode().unwrap())}),
            [2; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    refused(&home).await;
    refused(&remote).await;
    a.stop().await;
    b.stop().await;
}

/// T-IDENT-18. One person has a home on each of two servers that do not know
/// of each other, and one device key with a delegation for each server.
#[tokio::test]
async fn a_delegation_revoked_at_one_home_opens_no_session_at_another() {
    use client_server::{Server, credentials, key};
    use commonfabric_core_client::{Client, Entity, Failure, Journal, at};
    let dir = tempfile::tempdir().unwrap();
    let a = Server::start(&dir.path().join("a"), None, 99).await;
    let b = Server::start(&dir.path().join("b"), None, 98).await;
    let mut home = a.connect(Journal(dir.path().join("ada-a")), 1).await;
    let mut remote = b.connect(Journal(dir.path().join("ada-b")), 1).await;
    for owner in [&mut home, &mut remote] {
        assert_eq!(
            owner.create(true, None, [1; 32]).await.unwrap()["status"],
            "committed"
        );
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let issue = |server: u8| {
        Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(server).did().clone()),
            LinkKind::Represents,
            LinkScope::ALL,
            now,
            Some(now + 120_000),
        )
        .unwrap()
    };
    let device = |link: &Delegation, deployment| {
        let mut device = credentials(2, deployment);
        Arc::get_mut(&mut device).unwrap().chain.push(link.clone());
        device
    };
    let (on_a, on_b) = (issue(99), issue(98));
    let revoke = async |owner: &mut Client, link: &Delegation| {
        let proof = Revocation::sign(&key(1), key(1).did().clone(), Target::Id(link.id)).unwrap();
        let verb = at(
            &owner.home_address().unwrap(),
            Entity::SpaceInstance,
            vec!["revoke-delegation".into()],
        )
        .unwrap();
        let reply = owner
            .call(
                &verb,
                serde_json::json!({"revocation": hex::encode(proof.encode().unwrap())}),
                [2; 32],
                &mut |_| Ok(false),
            )
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
    };
    let refused = async |owner: &Client, link: &Delegation, deployment| {
        let Err(error) = owner.open_further_session(device(link, deployment)).await else {
            panic!("accepted a revoked device")
        };
        assert_eq!(
            error.downcast::<Failure>().unwrap().0["reason"],
            "authentication"
        );
    };
    // The client does not present a delegation to a server it does not name.
    let elsewhere = async || {
        let Err(error) = remote.open_further_session(device(&on_a, 98)).await else {
            panic!("presented a delegation for another server")
        };
        assert!(error.to_string().contains("not for this server"), "{error}");
    };
    drop(home.open_further_session(device(&on_a, 99)).await.unwrap());
    elsewhere().await;
    drop(
        remote
            .open_further_session(device(&on_b, 98))
            .await
            .unwrap(),
    );

    revoke(&mut home, &on_a).await;
    refused(&home, &on_a, 99).await;
    elsewhere().await;
    // Each delegation ends where it was in use. The home that is out of reach
    // changes nothing on the other server.
    a.stop().await;
    drop(
        remote
            .open_further_session(device(&on_b, 98))
            .await
            .unwrap(),
    );
    revoke(&mut remote, &on_b).await;
    refused(&remote, &on_b, 98).await;
    b.stop().await;
}
