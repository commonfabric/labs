//! The client library's side of the browser relay: a host and an agent of
//! the same person, each a `Client`, exchange a channel's messages.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "support/client_server.rs"]
mod client_server;

use client_server::{Server, credentials, key};
use commonfabric_core_client::{Client, ClientConfig, Journal};
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_protocol::browser::{FEATURE, Message};
use commonfabric_core_server::{browser::Limits, lifecycle::SessionConfig};
use std::sync::Arc;

#[tokio::test]
async fn a_host_and_an_agent_of_one_person_relay_a_channel_through_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = SessionConfig {
        browser_host: Some(Limits {
            max_unsent_bytes: 1 << 20,
            max_channels: 4,
        }),
        ..Default::default()
    };
    config.features.offers.push(FEATURE.into());
    let server = Server::start_with(dir.path(), None, 99, config, false).await;
    let mut weaver = server.connect(Journal(dir.path().join("weaver")), 1).await;
    // A chain is checked against its issuer's home space.
    assert_eq!(
        weaver.create(true, None, [90; 32]).await.unwrap()["status"],
        "committed"
    );
    let mut hosted = weaver.browser().unwrap();
    weaver.send_browser(&Message::Host).await.unwrap();
    let Some(Message::Hosting { host }) = hosted.recv().await else {
        panic!("no host")
    };

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let mut auth = credentials(2, 99);
    Arc::get_mut(&mut auth).unwrap().chain = vec![
        Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::EVERYTHING,
            now - 1000,
            Some(now + 30_000),
        )
        .unwrap(),
    ];
    let agent = Client::connect_with_config(
        &format!("ws://{}", server.addr),
        auth,
        Journal(dir.path().join("agent")),
        None,
        ClientConfig::default(),
    )
    .await
    .unwrap();
    let mut reached = agent.browser().unwrap();
    agent
        .send_browser(&Message::Reach {
            request: 3,
            host: Some(host),
        })
        .await
        .unwrap();
    let Some(Message::Reached { channel, .. }) = reached.recv().await else {
        panic!("not reached")
    };
    assert_eq!(hosted.recv().await, Some(Message::Channel { channel }));
    agent
        .send_browser(&Message::Relay {
            channel,
            bytes: vec![2, 0, 2],
        })
        .await
        .unwrap();
    assert_eq!(
        hosted.recv().await,
        Some(Message::Relay {
            channel,
            bytes: vec![2, 0, 2]
        })
    );
    drop(agent);
    server.stop().await;
}

#[tokio::test]
async fn a_server_that_relays_no_browser_host_is_refused_before_any_reach() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let client = server.connect(Journal(dir.path().join("agent")), 1).await;
    // A reach it sent would have no answer, so none is sent.
    assert!(client.browser().is_err());
    server.stop().await;
}
