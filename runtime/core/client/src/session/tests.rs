//! Signed loopback sessions share one socket and reuse the same request IDs.

use super::*;
use commonfabric_core_identity::{Kind, ReadsFor, Role};
use commonfabric_core_protocol::protocol::ClientMessage;
use commonfabric_core_protocol::session::{Closing, Refused};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::protocol::Role as SocketRole;

async fn pair() -> Result<(Socket, Socket)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let tcp = TcpStream::connect(listener.local_addr()?).await?;
    let (peer, _) = listener.accept().await?;
    Ok((
        WebSocketStream::from_raw_socket(MaybeTlsStream::Plain(tcp), SocketRole::Client, None)
            .await,
        WebSocketStream::from_raw_socket(MaybeTlsStream::Plain(peer), SocketRole::Server, None)
            .await,
    ))
}

fn credentials(seed: u8) -> Credentials {
    Credentials {
        signer: SigningKey::from_seed(&[seed; 32]),
        chain: vec![],
        scope: None,
        deployment: None,
    }
}

fn destination(server: &SigningKey) -> Result<Destination> {
    Ok(Destination {
        config: Default::default(),
        endpoint: "ws://localhost".into(),
        authority: Authority::new("localhost", None)?,
        deployment: server.did().clone(),
        journal: Journal(Default::default()),
    })
}

async fn send(peer: &mut Socket, session: u32, bytes: Vec<u8>) -> Result<()> {
    let route = Routing {
        session,
        max_sessions: (bytes[5] == 15).then_some(3),
        reads_for: None,
    };
    peer.send(Message::Binary(route.attach(bytes).unwrap().into()))
        .await?;
    Ok(())
}

async fn challenge(
    peer: &mut Socket,
    server: &SigningKey,
    number: u8,
    credentials: &Credentials,
    grant: Option<&ReadDelegation>,
) -> Result<Open> {
    let identity = server.did().to_string();
    let nonce = [number; 16];
    let challenge = Control::Challenge {
        nonce,
        identity: identity.clone(),
        time: 0,
        offers: vec!["base".into()],
        requires: vec![],
    };
    send(peer, 0, challenge.encode().unwrap()).await?;
    let bytes = binary(peer).await?;
    let Some(Control::Open(open)) = Control::decode(&bytes) else {
        panic!("Expected open")
    };
    assert_eq!(open.signing_key, credentials.signer.did().as_str());
    verify_principal_signature(
        &open.signing_key,
        &open_bytes(&nonce, &identity, "localhost"),
        &open.signature,
    )?;
    assert_eq!(
        open.chain,
        credentials
            .chain
            .iter()
            .map(|link| link.encode().unwrap())
            .collect::<Vec<_>>()
    );
    let route = Routing::decode(&bytes).unwrap();
    assert_eq!(
        route.reads_for,
        grant.map(|g| g.encode().unwrap()).as_deref()
    );
    Ok(open)
}

async fn welcome(
    peer: &mut Socket,
    server: &SigningKey,
    open: Open,
    principal: &MlDsa65Did,
    session: u32,
    expires: u64,
) -> Result<()> {
    let message = Control::Welcome {
        offers: vec![],
        principal: principal.to_string(),
        expires,
        renewal_nonce: [4 + session as u8; 16],
        retry_window_ms: 60000,
        limits: Limits {
            message: 65536,
            max_event_bytes: None,
            max_value_bytes: None,
            window: 100,
            events_per_second: 1,
        },
        token: [3 + session as u8; 32],
        server_signature: server
            .try_sign(&welcome_bytes(&open.client_nonce, principal.as_str()))?
            .to_vec(),
    };
    send(peer, session, message.encode().unwrap()).await
}

async fn renewal(peer: &mut Socket, session: u32, signer: &MlDsa65Did, nonce: u8) -> Result<()> {
    let bytes = binary(peer).await?;
    assert_eq!(Routing::decode(&bytes).unwrap().session, session);
    let Some(Control::Renew { signature }) = Control::decode(&bytes) else {
        panic!("Expected renewal")
    };
    verify_principal_signature(signer.as_str(), &renew_bytes(&[nonce; 16]), &signature)?;
    Ok(())
}

#[tokio::test]
async fn idle_lease_signs_the_current_nonce_and_reports_closing() -> Result<()> {
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let client = Client::authenticate(
        socket,
        "localhost".into(),
        destination(&server)?,
        person.clone(),
        None,
        None,
    );
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 2000).await?;
        renewal(&mut peer, 0, person.signer.did(), 4).await?;
        send(
            &mut peer,
            0,
            Control::Renewed {
                expires: 4000,
                renewal_nonce: [5; 16],
            }
            .encode()
            .unwrap(),
        )
        .await?;
        renewal(&mut peer, 0, person.signer.did(), 5).await?;
        send(
            &mut peer,
            0,
            Control::Closing {
                reason: Closing::Restart,
                retry_after_ms: Some(25),
            }
            .encode()
            .unwrap(),
        )
        .await
    };
    let receive = async {
        let client = client.await?;
        assert_eq!(client.token(), &[3; 32]);
        let status = client
            .routes
            .listen_for_close()
            .recv()
            .await
            .unwrap()
            .unwrap_err()
            .downcast::<Failure>()
            .unwrap()
            .0;
        assert_eq!(status["status"], "closing");
        assert_eq!(status["retry_after_ms"], 25);
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, receive) }).await??;
    Ok(())
}

#[tokio::test]
async fn further_sessions_route_overlapping_subscriptions_and_survive_refusal_and_expiry()
-> Result<()> {
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let mut profile = credentials(3);
    profile.chain.push(Delegation::issue(
        &person.signer,
        profile.signer.did().clone(),
        Kind::ActsFor,
        Scope::ALL,
        0,
        Some(120000),
    )?);
    let profile = Arc::new(profile);
    let grant = ReadDelegation::issue(
        &person.signer,
        profile.signer.did().clone(),
        ReadsFor,
        Scope {
            role: Role::Reader,
            ..Scope::ALL
        },
        0,
        Some(120000),
    )?;
    let vectors: Json = serde_json::from_str(include_str!("../../../abi/vectors/messages.json"))?;
    let message =
        |index: usize| hex::decode(vectors["accepted"][index]["hex"].as_str().unwrap()).unwrap();
    let subscribe = message(0);
    let event = message(3);
    let first = |id: u8| {
        let ServerMessage::First(mut baseline) = ServerMessage::decode(&message(7)).unwrap() else {
            panic!()
        };
        baseline.seq = 1;
        baseline.rows = vec![id];
        ServerMessage::First(baseline).encode().unwrap()
    };
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        assert_eq!(binary(&mut peer).await?, Further.encode());
        let open = challenge(&mut peer, &server, 2, &profile, Some(&grant)).await?;
        welcome(&mut peer, &server, open, profile.signer.did(), 7, 4000).await?;
        assert_eq!(binary(&mut peer).await?, Further.encode());
        challenge(&mut peer, &server, 3, &person, None).await?;
        send(
            &mut peer,
            0,
            Control::Refused {
                reason: Refused::Authentication,
                features: vec![],
                retry_after_ms: None,
            }
            .encode()
            .unwrap(),
        )
        .await?;
        assert_eq!(binary(&mut peer).await?, Further.encode());
        let open = challenge(&mut peer, &server, 4, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 8, 60000).await?;
        for request in [&subscribe, &event] {
            for id in [0, 7] {
                let bytes = binary(&mut peer).await?;
                assert_eq!(Routing::decode(&bytes).unwrap().session, id);
                assert_eq!(
                    ClientMessage::decode(&bytes)?,
                    ClientMessage::decode(request)?
                );
                if id == 0 {
                    assert_eq!(&bytes, request);
                }
            }
            if request == &subscribe {
                for id in [7, 0] {
                    send(&mut peer, id, first(id as u8)).await?;
                }
            }
        }
        send(
            &mut peer,
            0,
            Control::Closing {
                reason: Closing::Expired,
                retry_after_ms: None,
            }
            .encode()
            .unwrap(),
        )
        .await?;
        renewal(&mut peer, 7, profile.signer.did(), 11).await?;
        send(
            &mut peer,
            7,
            Control::Renewed {
                expires: 60000,
                renewal_nonce: [12; 16],
            }
            .encode()
            .unwrap(),
        )
        .await?;
        let ServerMessage::Frame(mut frame) = ServerMessage::decode(&message(8))? else {
            panic!()
        };
        frame.seq = 2;
        send(&mut peer, 7, ServerMessage::Frame(frame).encode()?).await
    };
    let clients = async {
        let a = Client::authenticate(
            socket,
            "localhost".into(),
            destination(&server)?,
            person.clone(),
            None,
            None,
        )
        .await?;
        let b = a
            .open_further_session_with_grant(profile.clone(), Some(grant.clone()))
            .await?;
        assert_eq!((a.session(), b.session()), (0, 7));
        assert_eq!(b.principal(), profile.signer.did());
        assert_ne!(a.token(), b.token());
        assert_ne!(a.journal.0, b.journal.0);
        let Err(error) = a.open_further_session(person.clone()).await else {
            panic!()
        };
        assert_eq!(
            error.downcast::<Failure>().unwrap().0["reason"],
            "authentication"
        );
        let c = b.open_further_session(person.clone()).await?;
        assert_eq!(c.session(), 8);
        assert_eq!(c.max_sessions, Some(3));
        let Err(error) = a.open_further_session(person.clone()).await else {
            panic!()
        };
        assert_eq!(error.to_string(), "Session limit reached");
        let mut first_a = a
            .start_request(Key::Request(11), subscribe.clone(), false)
            .await?;
        let mut first_b = b
            .start_request(Key::Request(11), subscribe.clone(), false)
            .await?;
        let mut replies = Vec::new();
        for (client, inbox) in [(&a, &mut first_a), (&b, &mut first_b)] {
            let ServerMessage::First(m) = ServerMessage::decode(&inbox.receive().await?)? else {
                panic!()
            };
            assert_eq!(m.rows, [client.session() as u8]);
            replies.push(
                client
                    .start_request(Key::Request(m.sub_id), event.clone(), false)
                    .await?,
            );
        }
        assert_eq!(
            replies[0]
                .receive()
                .await
                .unwrap_err()
                .downcast::<Failure>()
                .unwrap()
                .0["reason"],
            "expired"
        );
        assert!(!a.is_connected());
        assert!(
            a.start_request(Key::Request(8), event.clone(), false)
                .await
                .is_err()
        );
        let ServerMessage::Frame(frame) = ServerMessage::decode(&replies[1].receive().await?)?
        else {
            panic!()
        };
        assert_eq!(frame.seq, 2);
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, clients) }).await??;
    Ok(())
}

#[test]
fn private_roots_accept_pem_bundles_and_reject_empty_or_invalid_inputs() {
    let root = include_bytes!("test-root.crt.txt").as_slice();
    let config = |pem| ClientConfig {
        ca_roots: vec![pem],
        ..Default::default()
    };
    assert!(config([root, root].concat()).tls().is_ok());
    assert!(config(vec![]).tls().is_err());
    assert!(
        config(b"-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----".to_vec())
            .tls()
            .is_err()
    );
}

#[tokio::test]
async fn unsubscribe_runs_on_drop_and_close_before_the_next_request() -> Result<()> {
    use commonfabric_core_protocol::protocol::{FirstMessage, UnsubscribeMessage};

    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        for seq in 1..=2 {
            let ClientMessage::Subscribe(sub) = ClientMessage::decode(&binary(&mut peer).await?)?
            else {
                panic!()
            };
            send(
                &mut peer,
                0,
                ServerMessage::First(FirstMessage {
                    seq,
                    sub_id: sub.sub_id,
                    request_id: sub.request_id,
                    positions: Default::default(),
                    dictionaries: Default::default(),
                    rows: vec![],
                    support_rows: vec![],
                    changes: None,
                })
                .encode()?,
            )
            .await?;
            assert_eq!(
                ClientMessage::decode(&binary(&mut peer).await?)?,
                ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: sub.sub_id })
            );
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    let receive = async {
        let client = Client::authenticate(
            socket,
            "localhost".into(),
            destination(&server)?,
            person.clone(),
            None,
            None,
        )
        .await?;
        let base = client.home_address()?;
        for explicit in [true, false] {
            let mut sub = client
                .open_read(&base, [7; 32], 1, Default::default(), false)
                .await?;
            assert!(!sub.next().await?.delta);
            if explicit {
                sub.unfollow().await?;
            }
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, receive) }).await??;
    Ok(())
}

#[tokio::test]
async fn a_late_reply_cannot_complete_another_request() -> Result<()> {
    use commonfabric_core_protocol::resolve::{Resolve, Resolved, ResolvedMessage};
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        let first = Resolve::decode(&binary(&mut peer).await?).unwrap();
        let second = Resolve::decode(&binary(&mut peer).await?).unwrap();
        assert_ne!(first.request_id, second.request_id);
        let reply = |seq, request_id, result| {
            ResolvedMessage {
                seq,
                request_id,
                result,
            }
            .encode()
            .unwrap()
        };
        send(
            &mut peer,
            0,
            reply(1, second.request_id, Resolved::NotFound),
        )
        .await?;
        let third = Resolve::decode(&binary(&mut peer).await?).unwrap();
        send(
            &mut peer,
            0,
            reply(
                2,
                first.request_id,
                Resolved::Unavailable { retry_after_ms: 25 },
            ),
        )
        .await?;
        send(&mut peer, 0, reply(3, third.request_id, Resolved::NotFound)).await
    };
    let receive = async {
        let mut dest = destination(&server)?;
        dest.config = Arc::new(ClientConfig {
            request_timeout: Duration::from_millis(500),
            ..Default::default()
        });
        let client =
            Client::authenticate(socket, "localhost".into(), dest, person.clone(), None, None)
                .await?;
        let address = client.home_address()?;
        let handle = client.handle();
        let slow = handle.resolve(&address);
        tokio::pin!(slow);
        tokio::select! {
            biased;
            result = &mut slow => panic!("First finished before second: {result:?}"),
            result = handle.resolve(&address) => assert!(result.unwrap_err().is_not_found()),
        }
        assert!(slow.await.unwrap_err().is_timeout());
        assert!(handle.resolve(&address).await.unwrap_err().is_not_found());
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, receive) }).await??;
    Ok(())
}
