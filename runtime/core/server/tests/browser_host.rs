//! The browser relay through a real server: a session of the person's own
//! key hosts, a session that acts for the person with a chain that conveys
//! browsing reaches it, and a channel's bytes pass both ways unchanged.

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

use commonfabric_core_abi::session::*;
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_protocol::browser::{FEATURE, Message as Browser, Unreached};
use commonfabric_core_protocol::session::DISCLOSURE;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL},
    browser::Limits,
    http::serve_directory,
    lifecycle::{SessionConfig, chain::Policy, open_bytes},
};
use futures_util::{SinkExt, StreamExt};
use socket::{Socket, key};
use std::{fs, net::SocketAddr, sync::Arc};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

struct NoRevocations;

impl commonfabric_core_server::lifecycle::chain::Revocations for NoRevocations {
    fn revoked(
        &self,
        _: &commonfabric_core_identity::MlDsa65Did,
        _: commonfabric_core_identity::DelegationId,
        _: &commonfabric_core_identity::MlDsa65Did,
    ) -> Option<bool> {
        Some(false)
    }
    fn record(
        &self,
        _: &commonfabric_core_identity::MlDsa65Did,
        _: &commonfabric_core_identity::Target,
    ) -> HostResult<()> {
        Ok(())
    }
}

struct Server {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    _dir: tempfile::TempDir,
}

impl Server {
    async fn start() -> Self {
        Self::displaying(SessionConfig::default().display_caveats).await
    }

    /// A server whose sessions' displays admit these caveat kinds.
    async fn displaying(display_caveats: Vec<String>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let public = dir.path().join("public");
        fs::create_dir_all(&public).unwrap();
        installed::root(dir.path(), 1, &key(1), &fixture::fixture());
        let mut config = SessionConfig {
            delegations: Some(Policy {
                represents_ms: 120_000,
                reads_for_ms: 120_000,
                acts_for_ms: 60_000,
                revocations: Arc::new(NoRevocations),
            }),
            browser_host: Some(Limits {
                max_unsent_bytes: 1 << 20,
                max_channels: 4,
            }),
            display_caveats,
            ..Default::default()
        };
        config.features.offers.push(FEATURE.into());
        let auth = Auth::new(key(99), config).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("spaces"),
            Default::default(),
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            addr,
            stop,
            task,
            _dir: dir,
        }
    }

    async fn connect(&self, signer: u8, links: &[Delegation]) -> (Socket, Vec<String>) {
        let mut request = format!("ws://{}/ws", self.addr)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (inner, _) = connect_async(request).await.unwrap();
        let mut socket = Socket {
            inner,
            instance: [0; 32],
        };
        let Control::Challenge {
            nonce, identity, ..
        } = control(&mut socket).await
        else {
            panic!("no challenge")
        };
        let challenge = open_bytes(&nonce, &identity, &self.addr.to_string());
        let signing = key(signer);
        let mut open = Open {
            kind: ClientKind::Row,
            understands: vec!["base".into(), FEATURE.into(), DISCLOSURE.into()],
            requires: vec![],
            client_nonce: [7; 16],
            signing_key: signing.public_key().to_vec(),
            signature: signing.try_sign1(&challenge).unwrap(),
            chain: links
                .iter()
                .map(|link| link.encode_detached().unwrap())
                .collect(),
            keys: vec![],
            scope: None,
            client: None,
        };
        for link in links {
            if &link.issuer != signing.did() {
                open.present(link.issuer_key.as_slice());
            }
        }
        socket
            .send(Message::Binary(
                Control::Open(open).encode().unwrap().into(),
            ))
            .await
            .unwrap();
        let Control::Welcome { offers, .. } = control(&mut socket).await else {
            panic!("no welcome")
        };
        (socket, offers)
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn control(socket: &mut Socket) -> Control {
    let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
        panic!("not binary")
    };
    Control::decode(&bytes).unwrap()
}

async fn send(socket: &mut Socket, message: Browser) {
    socket
        .send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
}

async fn browser(socket: &mut Socket) -> Browser {
    loop {
        let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
            continue;
        };
        if let Some(message) = Browser::decode(&bytes) {
            return message;
        }
    }
}

fn acts_for(scope: Scope) -> Delegation {
    lasting(scope, 30_000)
}

fn lasting(scope: Scope, ms: u64) -> Delegation {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    Delegation::issue(
        &key(5),
        key(6).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        scope,
        now - 1000,
        Some(now + ms),
    )
    .unwrap()
}

#[tokio::test]
async fn only_the_persons_own_session_is_a_display_that_admits_a_web_pages_caveats() {
    let server = Server::start().await;
    let disclosed = |offers: &[String]| offers.iter().any(|f| f == DISCLOSURE);
    let (_weaver, offers) = server.connect(5, &[]).await;
    assert!(disclosed(&offers), "the person's own session");
    let (_agent, offers) = server.connect(6, &[acts_for(Scope::EVERYTHING)]).await;
    assert!(
        !disclosed(&offers),
        "an agent's acts for the person, and its display admits none"
    );
    server.stop().await;

    let server = Server::displaying(Vec::new()).await;
    let (_weaver, offers) = server.connect(5, &[]).await;
    assert!(
        !disclosed(&offers),
        "a deployment that admits none at a display"
    );
    server.stop().await;

    let other = SessionConfig {
        display_caveats: vec!["https://commonfabric.org/cfc/concepts/other".into()],
        ..Default::default()
    };
    assert!(
        Auth::new(key(99), other).is_err(),
        "a deployment admits only a web page's two"
    );
}

#[tokio::test]
async fn a_channel_ends_when_the_agents_link_stops_holding_and_another_persons_host_is_none() {
    let server = Server::start().await;
    let (mut weaver, _) = server.connect(5, &[]).await;
    send(&mut weaver, Browser::Host).await;
    let Browser::Hosting { .. } = browser(&mut weaver).await else {
        panic!("no host")
    };
    let (mut stranger, _) = server.connect(7, &[]).await;
    send(
        &mut stranger,
        Browser::Reach {
            request: 1,
            host: None,
        },
    )
    .await;
    assert_eq!(
        browser(&mut stranger).await,
        Browser::Unreached {
            request: 1,
            why: Unreached::NoHost
        },
        "another person's host is no host of this one's"
    );

    // A link that ends in two seconds: the server ends the session, and its
    // channel with it, when it stops holding.
    let (mut agent, _) = server
        .connect(6, &[lasting(Scope::EVERYTHING, 2_000)])
        .await;
    send(
        &mut agent,
        Browser::Reach {
            request: 2,
            host: None,
        },
    )
    .await;
    let Browser::Reached { channel, .. } = browser(&mut agent).await else {
        panic!("not reached")
    };
    assert_eq!(browser(&mut weaver).await, Browser::Channel { channel });
    assert_eq!(browser(&mut weaver).await, Browser::Unrelay { channel });
    server.stop().await;
}

#[tokio::test]
async fn relays_a_channel_between_the_persons_host_and_an_agent_that_may_browse() {
    let server = Server::start().await;
    let (mut weaver, offers) = server.connect(5, &[]).await;
    assert!(offers.iter().any(|f| f == FEATURE));
    send(&mut weaver, Browser::Host).await;
    let Browser::Hosting { host } = browser(&mut weaver).await else {
        panic!("no host")
    };

    let (mut agent, _) = server.connect(6, &[acts_for(Scope::EVERYTHING)]).await;
    send(&mut agent, Browser::Host).await;
    send(
        &mut agent,
        Browser::Reach {
            request: 1,
            host: None,
        },
    )
    .await;
    let Browser::Reached {
        request: 1,
        channel,
        host: reached,
    } = browser(&mut agent).await
    else {
        panic!("not reached")
    };
    assert_eq!(reached, host);
    assert_eq!(browser(&mut weaver).await, Browser::Channel { channel });

    let bytes: Vec<u8> = (0..=255).collect();
    send(
        &mut agent,
        Browser::Relay {
            channel,
            bytes: bytes.clone(),
        },
    )
    .await;
    assert_eq!(
        browser(&mut weaver).await,
        Browser::Relay { channel, bytes }
    );
    send(
        &mut weaver,
        Browser::Relay {
            channel,
            bytes: vec![1],
        },
    )
    .await;
    assert_eq!(
        browser(&mut agent).await,
        Browser::Relay {
            channel,
            bytes: vec![1]
        }
    );
    send(&mut agent, Browser::Unrelay { channel }).await;
    assert_eq!(browser(&mut weaver).await, Browser::Unrelay { channel });
    server.stop().await;
}

#[tokio::test]
async fn refuses_an_agent_whose_chain_conveys_no_browsing() {
    let server = Server::start().await;
    let (mut weaver, _) = server.connect(5, &[]).await;
    send(&mut weaver, Browser::Host).await;
    assert!(matches!(
        browser(&mut weaver).await,
        Browser::Hosting { .. }
    ));
    let (mut agent, _) = server.connect(6, &[acts_for(Scope::ALL)]).await;
    send(
        &mut agent,
        Browser::Reach {
            request: 2,
            host: None,
        },
    )
    .await;
    assert_eq!(
        browser(&mut agent).await,
        Browser::Unreached {
            request: 2,
            why: Unreached::Authority
        }
    );
    server.stop().await;
}
