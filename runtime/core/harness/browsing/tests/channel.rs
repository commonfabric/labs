//! The provider's channel against the stand-in host: a scope's sessions,
//! their kinds' rules, and the record the host keeps for the harness.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use harness_browsing::{
    channel::{Channel, Link, Sent, Unusable},
    message::*,
};
use harness_loop::BoxFuture;
use support::host::{Fixture, StandIn};
use tokio::sync::Notify;

fn web() -> BTreeMap<String, Fixture> {
    [(
        "https://shop.example/".to_string(),
        Fixture {
            title: "Shop".into(),
            text: "Bread".into(),
            elements: Vec::new(),
            ..Default::default()
        },
    )]
    .into()
}

/// What a request carries that keeps `byte` with its session.
fn kept(byte: u8) -> Sent {
    Sent {
        keep: Some(vec![byte]),
        ..Sent::default()
    }
}

async fn channel(host: &StandIn, scope: [u8; 16]) -> Channel {
    let (link, incoming) = host.connect();
    Channel::over(link, incoming, scope, false).await.unwrap()
}

#[tokio::test]
async fn a_scopes_sessions_and_kept_record_are_shared_by_its_channels_and_no_others() {
    let host = StandIn::new(web());
    let main = channel(&host, [1; 16]).await;
    assert!(main.has("keep"));
    let opened = main
        .perform(
            Some("s1"),
            Operation::SessionOpen {
                kind: Kind::LockedDown,
                address: Address::Url("https://shop.example/".into()),
            },
            kept(1),
        )
        .await;
    assert_eq!(opened.status, Status::Ok);
    assert_eq!(
        opened.opened,
        Some((Kind::LockedDown, Some("https://shop.example".into())))
    );
    assert!(opened.page.unwrap().tls);

    let reader = channel(&host, [1; 16]).await;
    let read = reader
        .perform(
            Some("s1"),
            Operation::Get {
                get: Get::Text,
                target: Some("main".into()),
            },
            kept(2),
        )
        .await;
    assert_eq!(read.text.as_deref(), Some("Bread"));
    assert_eq!(read.labels, [vec![1], vec![2]]);

    let off = main
        .perform(
            Some("s1"),
            Operation::Open(Address::Url("https://bank.example/".into())),
            Sent::default(),
        )
        .await;
    assert_eq!(off.status, Status::OffSite);

    let stranger = channel(&host, [2; 16]).await;
    let missing = stranger
        .perform(
            Some("s1"),
            Operation::Get {
                get: Get::Title,
                target: None,
            },
            Sent::default(),
        )
        .await;
    assert_eq!(missing.status, Status::SessionEnded);
    let listed = stranger
        .perform(None, Operation::SessionList, Sent::default())
        .await;
    assert!(listed.sessions.is_empty());
    let listed = reader
        .perform(None, Operation::SessionList, Sent::default())
        .await;
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].labels, [vec![1], vec![2]]);
}

#[tokio::test]
async fn a_request_after_the_scope_ends_settles_as_ended() {
    let host = StandIn::new(web());
    let main = channel(&host, [1; 16]).await;
    main.perform(
        Some("r1"),
        Operation::SessionOpen {
            kind: Kind::ReadOnly,
            address: Address::Url("https://shop.example/".into()),
        },
        Sent::default(),
    )
    .await;
    main.send(ToHost::EndScope).await.unwrap();
    let after = main
        .perform(Some("r1"), Operation::Screenshot, Sent::default())
        .await;
    assert_eq!(after.status, Status::SessionEnded);
    assert_eq!(host.log.lock().unwrap().ended, [[1; 16]]);
}

#[tokio::test]
async fn a_message_larger_than_a_channel_carries_is_refused_unsent_and_the_channel_stays() {
    let host = StandIn::new(web());
    let main = channel(&host, [1; 16]).await;
    let large = || vec![0; harness_browsing::wire::MAX_MESSAGE];
    assert_eq!(
        main.send(ToHost::Receipt(large())).await,
        Err(Unusable::TooLarge)
    );
    let too_large = main
        .perform(
            Some("s1"),
            Operation::Open(Address::Url(String::from_utf8(large()).unwrap())),
            Sent::default(),
        )
        .await;
    assert_eq!(too_large.status, Status::Failed);
    let before = host.log.lock().unwrap().requests.len();
    let opened = main
        .perform(
            Some("s1"),
            Operation::SessionOpen {
                kind: Kind::ReadOnly,
                address: Address::Url("https://shop.example/".into()),
            },
            Sent::default(),
        )
        .await;
    assert_eq!(opened.status, Status::Ok);
    let log = host.log.lock().unwrap();
    assert!(log.receipts.is_empty());
    assert_eq!(log.requests.len(), before + 1, "only the open went");
}

#[tokio::test]
async fn a_host_that_keeps_no_label_or_checks_no_audience_gets_no_request() {
    for lacks in ["keep", "audience", "sessions"] {
        let host = StandIn::new(web());
        host.log.lock().unwrap().lacks = vec![lacks];
        let (link, incoming) = host.connect();
        let opened = Channel::over(link, incoming, [1; 16], false).await;
        assert_eq!(opened.err(), Some(Unusable::Unsupported), "{lacks}");
    }
}

#[tokio::test]
async fn a_request_the_harness_stops_waiting_for_is_withdrawn() {
    let host = StandIn::new(web());
    host.log.lock().unwrap().waits = true;
    let main = channel(&host, [1; 16]).await;
    main.perform(
        Some("s1"),
        Operation::SessionOpen {
            kind: Kind::LockedDown,
            address: Address::Url("https://shop.example/".into()),
        },
        Sent::default(),
    )
    .await;
    let handoff = main.perform(
        Some("s1"),
        Operation::Handoff(Reason::Choice),
        Sent::default(),
    );
    tokio::select! {
        _ = handoff => panic!("the person never answers"),
        () = host.asked.notified() => {}
    }
    host.withdrawn.notified().await;
    {
        let log = host.log.lock().unwrap();
        let (_, asked) = log.requests.last().unwrap();
        assert_eq!(log.withdrawn, [asked.id]);
    }
    // A request it waits for to the end is not withdrawn.
    let listed = main
        .perform(None, Operation::SessionList, Sent::default())
        .await;
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(host.log.lock().unwrap().withdrawn.len(), 1);
}

/// A link to the stand-in host that holds the first request it is given
/// until it is let go, as a slow link does, and records each message.
struct Stalling {
    host: Arc<dyn Link>,
    given: Mutex<Vec<ToHost>>,
    stalled: Notify,
    go: Notify,
}

impl Link for Stalling {
    fn send(&self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Unusable>> {
        Box::pin(async move {
            let Received::Known(message) = ToHost::decode(&bytes) else {
                panic!("the harness sent what it cannot read");
            };
            let first = {
                let mut given = self.given.lock().unwrap();
                let first = matches!(message, ToHost::Request(_))
                    && !given.iter().any(|m| matches!(m, ToHost::Request(_)));
                given.push(message);
                first
            };
            if first {
                self.stalled.notify_one();
                self.go.notified().await;
            }
            self.host.send(bytes).await
        })
    }
}

#[test]
fn a_request_its_caller_stops_waiting_for_is_withdrawn_after_it_and_outside_a_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let host = StandIn::new(web());
    host.log.lock().unwrap().waits = true;
    let (to_host, incoming) = host.connect();
    let link = Arc::new(Stalling {
        host: to_host,
        given: Mutex::default(),
        stalled: Notify::new(),
        go: Notify::new(),
    });
    let channel = runtime
        .block_on(Channel::over(link.clone(), incoming, [1; 16], false))
        .unwrap();
    // Its caller stops waiting while the link still sends it.
    let mut open = Box::pin(channel.perform(
        Some("s1"),
        Operation::SessionOpen {
            kind: Kind::LockedDown,
            address: Address::Url("https://shop.example/".into()),
        },
        Sent::default(),
    ));
    runtime.block_on(async {
        tokio::select! {
            _ = &mut open => panic!("the link holds it"),
            () = link.stalled.notified() => {}
        }
    });
    drop(open);
    let listed = runtime.block_on(async {
        link.go.notify_one();
        channel
            .perform(None, Operation::SessionList, Sent::default())
            .await
    });
    assert_eq!(listed.sessions.len(), 1, "the request went whole");
    let ids = |given: &[ToHost]| -> Vec<(&'static str, u64)> {
        given
            .iter()
            .filter_map(|m| match m {
                ToHost::Request(r) => Some(("request", r.id)),
                ToHost::Withdraw(id) => Some(("withdraw", *id)),
                _ => None,
            })
            .collect()
    };
    let given = link.given.lock().unwrap().clone();
    assert_eq!(
        ids(&given),
        [("request", 1), ("withdraw", 1), ("request", 2)],
        "withdrawn after it went, and before what follows"
    );
    // Its caller stops waiting for the person outside any runtime, as a
    // run's task does when its runtime ends.
    let mut handoff = Box::pin(channel.perform(
        Some("s1"),
        Operation::Handoff(Reason::Choice),
        Sent::default(),
    ));
    runtime.block_on(async {
        tokio::select! {
            _ = &mut handoff => panic!("the person never answers"),
            () = host.asked.notified() => {}
        }
    });
    drop(handoff);
    runtime.block_on(host.withdrawn.notified());
    assert_eq!(host.log.lock().unwrap().withdrawn, [3]);
}

#[test]
fn the_person_is_the_chains_principal_or_with_no_chain_the_keys_own() {
    use commonfabric_core_identity::{Delegation, Kind, Scope, SigningKey};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("browsing-identities");
    std::fs::create_dir_all(&dir).unwrap();
    let identity = dir.join("agent.key");
    std::fs::write(&identity, [2; 32]).unwrap();
    let agent = SigningKey::from_seed(&[2; 32]).did().clone();
    let person = SigningKey::from_seed(&[1; 32]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let now = u64::try_from(now).unwrap();
    let server = SigningKey::from_seed(&[3; 32]).did().clone();
    let link = Delegation::issue(
        &person,
        agent.clone(),
        Some(server),
        Kind::ActsFor,
        Scope::EVERYTHING,
        now - 1000,
        Some(now + 600_000),
    )
    .unwrap();
    let chain = dir.join("person-to-agent.link");
    std::fs::write(&chain, link.encode().unwrap()).unwrap();
    for (delegation, principal) in [
        (vec![chain], person.did().clone()),
        (Vec::new(), agent.clone()),
    ] {
        let connect = harness_browsing::channel::Connect {
            server: "ws://row.test".into(),
            deployment: agent.to_string(),
            identity: identity.clone(),
            delegation,
            journal: dir.join("journal"),
        };
        assert_eq!(connect.identities().unwrap(), (principal, agent.clone()));
    }
}
