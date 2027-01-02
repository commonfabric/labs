//! Signed loopback sessions share one socket and reuse the same request IDs.

use super::*;
use crate::Label;
use commonfabric_core_identity::{Kind, ReadsFor, Role};
use commonfabric_core_protocol::lifecycle::open_bytes;
use commonfabric_core_protocol::protocol::ClientMessage;
use commonfabric_core_protocol::{cose, interaction};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::protocol::Role as SocketRole;

#[test]
fn wss_sessions_offer_hybrid_post_quantum_key_exchange_first() {
    assert_eq!(
        ClientConfig::default()
            .tls()
            .unwrap()
            .crypto_provider()
            .kx_groups[0]
            .name(),
        tokio_rustls::rustls::NamedGroup::X25519MLKEM768
    );
}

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
        ..Default::default()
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
) -> Result<(Open, interaction::Session)> {
    challenge_for("localhost", peer, server, number, credentials, grant).await
}

/// Challenges a client whose `open` must be signed for `authority`.
async fn challenge_for(
    authority: &str,
    peer: &mut Socket,
    server: &SigningKey,
    number: u8,
    credentials: &Credentials,
    grant: Option<&ReadDelegation>,
) -> Result<(Open, interaction::Session)> {
    let bytes = answer(peer, server, number).await?;
    opened(authority, server, number, credentials, grant, &bytes)
}

/// Sends the challenge `number` and returns the client's answer.
async fn answer(peer: &mut Socket, server: &SigningKey, number: u8) -> Result<Vec<u8>> {
    let challenge = Control::Challenge {
        nonce: [number; 16],
        identity: server.did().to_string(),
        time: 0,
        offers: vec!["base".into(), D52_COMPACT.into()],
        requires: vec![],
    };
    send(peer, 0, challenge.encode().unwrap()).await?;
    binary(peer).await
}

/// Checks the `open` that answers the challenge `number`.
fn opened(
    authority: &str,
    server: &SigningKey,
    number: u8,
    credentials: &Credentials,
    grant: Option<&ReadDelegation>,
    bytes: &[u8],
) -> Result<(Open, interaction::Session)> {
    let identity = server.did().to_string();
    let nonce = [number; 16];
    let Some(Control::Open(open)) = Control::decode(bytes) else {
        panic!("Expected open")
    };
    let signer = &credentials.signer;
    // A connection's first `open` presents the key in full, as the server
    // requires. Each test opens its first session with nonce one.
    assert!(
        open.signing_key == signer.public_key()
            || (number > 1
                && open.signing_key
                    == commonfabric_core_identity::key_thumbprint(signer.public_key()))
    );
    let statement = cose::to_be_signed(&open_bytes(&nonce, &identity, authority));
    commonfabric_core_identity::verify_signature(
        signer.public_key(),
        &statement,
        cose::read_sign1(&open.signature).expect("COSE_Sign1"),
    )?;
    assert_eq!(
        open.chain,
        credentials
            .chain
            .iter()
            .map(|link| link.encode_detached().unwrap())
            .collect::<Vec<_>>()
    );
    let route = Routing::decode(bytes).unwrap();
    assert_eq!(
        route.reads_for,
        grant.map(|g| g.encode_detached().unwrap()).as_deref()
    );
    let binding = interaction::Session {
        session_slot: 0,
        session_anchor: commonfabric_core_identity::session_anchor(
            server.did().as_str(),
            &nonce,
            &open.client_nonce,
            credentials.signer.public_key(),
        ),
        welcome: Some(interaction::Limits {
            micro_mac_key: [7; 32],
            seal_age_ms: 500,
            max_unsealed_frames: 2,
            max_unsealed_bytes: 1024,
            seal_deadline_ms: 1000,
            render_validity_ms: 60000,
        }),
    };
    Ok((open, binding))
}

async fn welcome(
    peer: &mut Socket,
    server: &SigningKey,
    (open, mut binding): (Open, interaction::Session),
    principal: &MlDsa65Did,
    session: u32,
    expires: u64,
) -> Result<()> {
    let message = welcome_message(server, &open, principal, session, expires)?;
    binding.session_slot = session.try_into()?;
    send(
        peer,
        session,
        binding.attach(&message.encode().unwrap()).unwrap(),
    )
    .await
}

fn welcome_message(
    server: &SigningKey,
    open: &Open,
    principal: &MlDsa65Did,
    session: u32,
    expires: u64,
) -> Result<Control> {
    Ok(Control::Welcome {
        offers: vec![D52_COMPACT.into()],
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
        server_key: Some(server.public_key().to_vec()),
        server_signature: server
            .try_sign1(&welcome_bytes(&open.client_nonce, principal.as_str()))?
            .to_vec(),
    })
}

async fn renewal(peer: &mut Socket, session: u32, signer: &SigningKey, nonce: u8) -> Result<()> {
    let bytes = binary(peer).await?;
    assert_eq!(Routing::decode(&bytes).unwrap().session, session);
    let Some(Control::Renew { signature }) = Control::decode(&bytes) else {
        panic!("Expected renewal")
    };
    commonfabric_core_identity::verify_cose(
        signer.public_key(),
        &renew_bytes(&[nonce; 16]),
        &signature,
    )?;
    Ok(())
}

async fn reject_incomplete_welcome(missing_binding: bool) -> Result<()> {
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
        let (open, binding) = challenge(&mut peer, &server, 1, &person, None).await?;
        let mut message = welcome_message(&server, &open, person.signer.did(), 0, 60000)?;
        let bytes = if missing_binding {
            message.encode().unwrap()
        } else {
            let Control::Welcome { offers, .. } = &mut message else {
                unreachable!()
            };
            offers.clear();
            binding.attach(&message.encode().unwrap()).unwrap()
        };
        send(&mut peer, 0, bytes).await
    };
    let (result, sent) = tokio::join!(client, respond);
    sent?;
    assert!(result.is_err());
    Ok(())
}

#[tokio::test]
async fn signed_welcome_requires_compact_offer() -> Result<()> {
    reject_incomplete_welcome(false).await
}

#[tokio::test]
async fn signed_welcome_requires_interaction_binding() -> Result<()> {
    reject_incomplete_welcome(true).await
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
        renewal(&mut peer, 0, &person.signer, 4).await?;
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
        renewal(&mut peer, 0, &person.signer, 5).await?;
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

/// The first session and a further one state how far the request that the client
/// works on is from an act of a person (VIEW-70).
#[tokio::test]
async fn each_session_states_the_count_of_the_request_that_its_client_works_on() -> Result<()> {
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let mut destination = destination(&server)?;
    destination.config = Arc::new(ClientConfig {
        hops: 5,
        ..Default::default()
    });
    let respond = async {
        for number in 1..=2 {
            if number > 1 {
                assert_eq!(binary(&mut peer).await?, Further.encode());
            }
            let bytes = answer(&mut peer, &server, number).await?;
            assert_eq!(Routing::decode(&bytes).unwrap().hops, 5);
            let open = opened("localhost", &server, number, &person, None, &bytes)?;
            let session = u32::from(number) - 1;
            welcome(
                &mut peer,
                &server,
                open,
                person.signer.did(),
                session,
                60000,
            )
            .await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    let clients = async {
        let host = "localhost".into();
        let first = Client::authenticate(socket, host, destination, person.clone(), None, None);
        let first = first.await?;
        let further = first.open_further_session(person.clone()).await?;
        assert_eq!((first.session(), further.session()), (0, 1));
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, clients) }).await??;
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
        Some(server.did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        0,
        Some(120000),
    )?);
    let profile = Arc::new(profile);
    let grant = ReadDelegation::issue(
        &person.signer,
        profile.signer.did().clone(),
        Some(server.did().clone()),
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
        renewal(&mut peer, 7, &profile.signer, 11).await?;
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
        assert_eq!(a.requester_home()?, a.home_address()?);
        assert_eq!(b.requester_home()?, a.home_address()?);
        assert_ne!(b.requester_home()?, b.home_address()?);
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

#[tokio::test]
async fn a_protocol_end_reaches_its_own_request_and_leaves_the_other_session_open() -> Result<()> {
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let vectors: Json = serde_json::from_str(include_str!("../../../abi/vectors/messages.json"))?;
    let message =
        |index: usize| hex::decode(vectors["accepted"][index]["hex"].as_str().unwrap()).unwrap();
    let event = message(3);
    let ServerMessage::Frame(mut frame) = ServerMessage::decode(&message(8))? else {
        panic!()
    };
    frame.seq = 1;
    let key = Key::Request(frame.deltas[0].sub_id);
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        assert_eq!(binary(&mut peer).await?, Further.encode());
        let open = challenge(&mut peer, &server, 2, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 7, 60000).await?;
        for id in [0, 7] {
            let bytes = binary(&mut peer).await?;
            assert_eq!(Routing::decode(&bytes).unwrap().session, id);
        }
        let closing = Control::Closing {
            reason: Closing::Protocol,
            retry_after_ms: None,
        }
        .encode()
        .unwrap();
        assert_eq!(closing.last(), Some(&4));
        send(&mut peer, 0, closing).await?;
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
        let b = a.open_further_session(person.clone()).await?;
        let mut replies = Vec::new();
        for client in [&a, &b] {
            replies.push(client.start_request(key, event.clone(), false).await?);
        }
        let error = replies[0].receive().await.unwrap_err();
        let error = error.downcast::<Failure>().unwrap().0;
        assert_eq!(
            (&error["status"], &error["reason"]),
            (&json!("closing"), &json!("protocol"))
        );
        assert!(!a.is_connected());
        replies[1].receive().await?;
        assert!(b.is_connected());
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
    let (started, reading) = tokio::sync::oneshot::channel();
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        let (ClientMessage::Subscribe(canceled), _) =
            ClientMessage::decode_read(&binary(&mut peer).await?)?
        else {
            panic!()
        };
        started.send(()).unwrap();
        assert_eq!(
            ClientMessage::decode(&binary(&mut peer).await?)?,
            ClientMessage::Unsubscribe(UnsubscribeMessage {
                sub_id: canceled.sub_id
            })
        );
        for seq in 1..=3 {
            let (ClientMessage::Subscribe(sub), options) =
                ClientMessage::decode_read(&binary(&mut peer).await?)?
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
            assert_eq!(options.once, seq == 1);
            if options.once {
                continue;
            }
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
        tokio::select! {
            _ = client.open_read(&base, [7; 32], 1, Default::default(), true) => panic!("no reply"),
            result = reading => result?,
        }
        // A completed one-time read needs no unsubscribe.
        drop(
            client
                .open_read(&base, [7; 32], 1, Default::default(), true)
                .await?,
        );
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
async fn canceling_a_description_sends_no_unsubscribe_before_the_next_request() -> Result<()> {
    use commonfabric_core_ir::plan::{LineageId, PlanHash};
    use commonfabric_core_protocol::resolve::{Kind, Resolve, Resolved, ResolvedMessage};

    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let space = client.principal().digest();
    let address = crate::at(&client.home_address()?, crate::Entity::Row([6; 32]), vec![])?;
    let canceled = tokio::select! {
        _ = client.describe_labeled(&address) => panic!("The peer has not replied"),
        bytes = binary(&mut peer) => Resolve::decode(&bytes?).unwrap(),
    };
    let respond = async {
        // The next message must be the new resolution, even though the first
        // request ended without an answer.
        describe_target(&mut peer, space).await?;
        let next = Resolve::decode(&binary(&mut peer).await?).unwrap();
        assert_ne!(next.request_id, canceled.request_id);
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
            reply(3, canceled.request_id, Resolved::NotFound),
        )
        .await?;
        let found = Resolved::Found {
            kind: Kind::Instance {
                lineage: LineageId([4; 32]),
                plan: PlanHash([5; 32]),
            },
            space,
            entity: [6; 32],
            canonical: next.address,
        };
        send(&mut peer, 0, reply(4, next.request_id, found)).await
    };
    let receive = async {
        let described = client.describe(&address).await?;
        assert_eq!(described["exports"][0]["name"], "items");
        assert_eq!(described["exports"][1]["name"], "reset");
        // A late miss for the canceled request leaves the cached description
        // available after the server confirms the same plan.
        let cached = client.describe_labeled(&address).await?;
        assert_eq!(cached.plan_hash, PlanHash([5; 32]));
        assert_eq!(cached.exports[0].name, "items");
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

/// Opens a loopback lease where rediscovery would return `ClientError::Usage`.
async fn journal_session(journal: Journal) -> Result<(Client, Socket)> {
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let mut dest = destination(&server)?;
    dest.endpoint.clear();
    dest.journal = journal;
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await
    };
    let client = Client::authenticate(socket, "localhost".into(), dest, person.clone(), None, None);
    let (client, ()) = tokio::try_join!(client, respond)?;
    Ok((client, peer))
}

#[tokio::test]
async fn timed_out_create_stays_pending_and_replays_on_the_original_handle() -> Result<()> {
    use commonfabric_core_protocol::space::{Create, CreateResult, Created};

    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    let handle = client.handle();
    Arc::make_mut(&mut client.config).request_timeout = Duration::from_millis(20);
    let id = [3; 32];
    let error = client.create(true, None, id).await.unwrap_err();
    assert!(
        matches!(error.downcast_ref(), Some(ClientError::Timeout)),
        "{error}"
    );
    assert!(handle.is_connected());
    assert_eq!(journal.list(true)?.len(), 1);
    let original = Create::decode(&binary(&mut peer).await?).unwrap();
    let respond = async {
        let replay = Create::decode(&binary(&mut peer).await?).unwrap();
        assert_ne!(original.request_id, replay.request_id);
        assert_eq!(original.genesis, replay.genesis);
        let reply = Created {
            seq: 1,
            request_id: replay.request_id,
            result: CreateResult::Created {
                space_id: replay.genesis.space_id,
                generation: 1,
                space_instance: [4; 32],
            },
        };
        send(&mut peer, 0, reply.encode().unwrap()).await
    };
    let (reply, ()) = tokio::try_join!(async { Ok(handle.replay(id).await?) }, respond)?;
    assert_eq!(reply["status"], "committed");
    assert!(journal.list(true)?.is_empty());
    Ok(())
}

fn items_query() -> commonfabric_core_protocol::describe::Export {
    use commonfabric_core_ir::plan::WorkCounts;
    use commonfabric_core_protocol::describe::{Export, ExportKind, Field, Type};
    Export {
        id: 17,
        name: "items".into(),
        kind: ExportKind::Query,
        description: None,
        parameters: vec![],
        rows: Some(Type::Record(vec![Field {
            id: 1,
            name: "title".into(),
            optional: true,
            label: String::new(),
            ty: Type::Scalar("text".into()),
        }])),
        event: None,
        result: None,
        effects: vec![],
        requirements: vec![],
        work: WorkCounts {
            rows_returned: true,
            changes_since_read: false,
            relations_scanned: Default::default(),
            reference_hops: 0,
            other_spaces: 0,
            first_result_round_trips: 1,
        },
        needs_person: false,
        callable: None,
    }
}

#[tokio::test]
async fn json_numbers_reproduce_the_typed_event_and_query_bytes() -> Result<()> {
    use commonfabric_core_ir::plan::{Number, PlanHash};
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments, encode_parameters},
        describe::{ExportKind, Field, Type},
        outcome::Value,
    };
    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let address = client.home_address()?;
    let mut query = items_query();
    query.parameters = vec![Field {
        id: 1,
        name: "n".into(),
        optional: false,
        label: String::new(),
        ty: Type::Scalar("number".into()),
    }];
    let mut verb = items_query();
    verb.kind = ExportKind::Verb;
    verb.event = Some(Type::Record(query.parameters.clone()));
    for n in [0.0, -0.0, -7.25, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let output = crate::values::output(&Value::number(n), &address)?;
        let args = serde_json::json!({"n": output});
        let number = || Argument::Number(Number::new(n));
        let (event, _) = crate::values::event(
            &mut client,
            &address,
            [1; 32],
            PlanHash([2; 32]),
            &verb,
            [3; 32],
            &args,
        )
        .await?;
        assert_eq!(
            event.arguments,
            encode_arguments(&[(1, number())].into()).unwrap()
        );
        assert_eq!(
            client.parameters(&address, &query, &args).await?,
            encode_parameters(&[number()]).unwrap()
        );
    }
    Ok(())
}

#[tokio::test]
async fn receipt_integers_bytes_and_rows_survive_native_json_and_typed_conversion() -> Result<()> {
    use crate::TypedValue;
    use commonfabric_core_ir::plan::{Bytes, PlanHash};
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments},
        describe::{ExportKind, Field, Type},
        outcome::{Disposition, Outcome, Positions, Response, Shown, Value},
    };

    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let address = client.home_address()?;
    let row = std::array::from_fn(|i| i as u8);
    let target = crate::at(&address, crate::Entity::Row(row), vec![])?.to_string();
    let field = |id, name: &str, ty| Field {
        id,
        name: name.into(),
        optional: false,
        label: String::new(),
        ty,
    };
    let mut verb = items_query();
    verb.kind = ExportKind::Verb;
    verb.event = Some(Type::Record(vec![
        field(1, "count", Type::Scalar("int".into())),
        field(2, "data", Type::Scalar("bytes".into())),
        field(3, "target", Type::Reference(19)),
    ]));
    let mut encode = async |args: &Json| {
        crate::values::event(
            &mut client,
            &address,
            [1; 32],
            PlanHash([2; 32]),
            &verb,
            [3; 32],
            args,
        )
        .await
        .map(|(event, _)| event.arguments)
    };

    for (n, data, hex) in [
        (i64::MIN, vec![], ""),
        (-9_007_199_254_740_993, vec![0], "00"),
        (9_007_199_254_740_993, vec![0, 128, 255], "0080ff"),
        (i64::MAX, vec![255, 0], "ff00"),
    ] {
        let result = Value::Record(
            [
                (1, Value::Int(n)),
                (2, Value::Bytes(data.clone())),
                (3, Value::Ref(row)),
            ]
            .into(),
        );
        let wire = Response::Settled(Outcome {
            event: None,
            request: None,
            generation: 1,
            not_kept: vec![],
            observation: None,
            disposition: Disposition::Committed {
                positions: Positions::default(),
                result: Shown::Value(result),
                minted: vec![],
            },
        })
        .encode()
        .unwrap();
        let Response::Settled(receipt) = Response::decode(None, &wire).unwrap() else {
            panic!("Expected a receipt")
        };
        let json = serde_json::to_vec(&crate::values::receipt(&receipt, &address)?)?;
        let mut reply: Json = serde_json::from_slice(&json)?;
        let mut args = reply["result"].take();
        assert_eq!(args, json!({"1":n, "2":hex, "3":target}));

        let Disposition::Committed {
            result: Shown::Value(value),
            ..
        } = receipt.disposition
        else {
            panic!("Expected a visible value")
        };
        assert_eq!(crate::values::reference_paths(&value), ["/3"]);
        assert_eq!(
            TypedValue::try_from(value)?,
            TypedValue::Record(
                [
                    (1, TypedValue::Int(n)),
                    (2, TypedValue::Bytes(data.clone())),
                    (3, TypedValue::Ref(row))
                ]
                .into()
            )
        );

        let expected = |reference| {
            encode_arguments(
                &[
                    (1, Argument::Int(n)),
                    (2, Argument::Bytes(Bytes(data.clone()))),
                    (3, reference),
                ]
                .into(),
            )
            .unwrap()
        };
        assert_eq!(
            encode(&args).await?,
            expected(Argument::Text(target.as_str().into()))
        );
        args["3"] = json!({"address": target, "relation": 7});
        assert_eq!(encode(&args).await?, expected(Argument::Row(7, row)));
    }
    Ok(())
}

#[tokio::test]
async fn principal_arrays_require_a_canonical_did_for_every_element() -> Result<()> {
    use commonfabric_core_protocol::describe::{Field, Type};
    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let address = client.home_address()?;
    let mut verb = items_query();
    verb.kind = commonfabric_core_protocol::describe::ExportKind::Verb;
    verb.event = Some(Type::Record(vec![Field {
        id: 1,
        name: "team".into(),
        optional: false,
        label: String::new(),
        ty: Type::Array(Box::new(Type::Scalar("principal".into()))),
    }]));
    let did = client.principal().to_string();
    let mut encode = async |roster| {
        crate::values::event(
            &mut client,
            &address,
            [1; 32],
            commonfabric_core_ir::plan::PlanHash([2; 32]),
            &verb,
            [3; 32],
            &serde_json::json!({"team":roster}),
        )
        .await
    };
    encode(serde_json::json!([did])).await?;
    for roster in [
        serde_json::json!(["not-a-did"]),
        serde_json::json!([did, "not-a-did"]),
    ] {
        assert!(encode(roster).await.is_err());
    }
    Ok(())
}

/// Reads a type as `messages.json` writes it.
fn declared(json: &Json) -> commonfabric_core_protocol::describe::Type {
    use commonfabric_core_protocol::describe::{Field, Type};
    let inner = || Box::new(declared(&json["element"]));
    let number = |json: &Json| json.as_u64().unwrap().try_into().unwrap();
    let fields = || {
        let field = |f: &Json| Field {
            id: number(&f["id"]),
            name: f["name"].as_str().unwrap().into(),
            optional: f["optional"].as_bool().unwrap(),
            label: String::new(),
            ty: declared(&f["type"]),
        };
        json["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(field)
            .collect()
    };
    match json["kind"].as_str().unwrap() {
        "scalar" => Type::Scalar(json["name"].as_str().unwrap().into()),
        "array" => Type::Array(inner()),
        "optional" => Type::Optional(inner()),
        "record" => Type::Record(fields()),
        "union" => Type::Union(fields()),
        "reference" => Type::Reference(number(&json["rowType"])),
        "instance" => Type::Instance(number(&json["interfaceId"])),
        kind => panic!("Unknown kind {kind}"),
    }
}

/// The file holds, for each kind of type, the JSON texts that an event takes.
#[tokio::test]
async fn an_event_takes_exactly_the_values_of_the_shared_file() -> Result<()> {
    use commonfabric_core_ir::plan::{LineageId, PlanHash};
    use commonfabric_core_protocol::describe::{ExportKind, Field, Type};
    use commonfabric_core_protocol::resolve::{Kind, Resolve, Resolved, ResolvedMessage};
    let file: Json = serde_json::from_str(include_str!("../../../abi/vectors/arguments.json"))?;
    let target = commonfabric_core_address::parse_strict(file["target"].as_str().unwrap())?;
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;

    // Every address belongs to an instance.
    let resolves = async {
        for seq in 1.. {
            let request = Resolve::decode(&binary(&mut peer).await?).unwrap();
            let address = commonfabric_core_address::parse_strict(&request.address)?;
            let reply = ResolvedMessage {
                seq,
                request_id: request.request_id,
                result: Resolved::Found {
                    kind: Kind::Instance {
                        lineage: LineageId([1; 32]),
                        plan: PlanHash([2; 32]),
                    },
                    space: crate::space(&address)?,
                    entity: [0; 32],
                    canonical: request.address,
                },
            };
            send(&mut peer, 0, reply.encode().unwrap()).await?;
        }
        Ok(())
    };
    let checks = async {
        for case in file["cases"].as_array().unwrap() {
            let mut verb = items_query();
            verb.kind = ExportKind::Verb;
            verb.event = Some(Type::Record(vec![Field {
                id: 0,
                name: "value".into(),
                optional: false,
                label: String::new(),
                ty: declared(&case["type"]),
            }]));
            for (list, taken) in [("takes", true), ("takesByNumber", true), ("refuses", false)] {
                for value in case[list].as_array().into_iter().flatten() {
                    let text = format!(r#"{{"value":{}}}"#, value.as_str().unwrap());
                    let event = match serde_json::from_str(&text) {
                        Ok(args) => {
                            let plan = PlanHash([2; 32]);
                            let id = [3; 32];
                            crate::values::event(
                                &mut client,
                                &target,
                                [1; 32],
                                plan,
                                &verb,
                                id,
                                &args,
                            )
                            .await
                        }
                        Err(e) => Err(e.into()),
                    };
                    assert_eq!(event.is_ok(), taken, "{} {text}", case["name"]);
                }
            }
        }
        Ok(())
    };
    timeout(TIMEOUT, async {
        tokio::select! {
            done = checks => done,
            done = resolves => done,
        }
    })
    .await?
}

/// Resolves one instance with an empty verb and a query backed by a separate view.
async fn describe_target(peer: &mut Socket, space: Id) -> Result<()> {
    describe_export(peer, space, items_query()).await
}

/// Describes a target with `query` and a verb.
async fn describe_export(
    peer: &mut Socket,
    space: Id,
    query: commonfabric_core_protocol::describe::Export,
) -> Result<()> {
    use commonfabric_core_protocol::describe::Type;
    describe_verb(peer, space, query, Type::Record(vec![])).await
}

/// Describes a target with `query` and a verb that takes `event`.
async fn describe_verb(
    peer: &mut Socket,
    space: Id,
    query: commonfabric_core_protocol::describe::Export,
    event: commonfabric_core_protocol::describe::Type,
) -> Result<()> {
    use commonfabric_core_ir::plan::{LineageId, PlanHash};
    use commonfabric_core_protocol::{
        describe::{Callable, Describe, Described, Export, ExportKind, Type},
        resolve::{Kind, Resolve, Resolved, ResolvedMessage},
    };
    let target = Resolve::decode(&binary(peer).await?).unwrap();
    let lineage = LineageId([4; 32]);
    let plan = PlanHash([5; 32]);
    let resolved = ResolvedMessage {
        seq: 1,
        request_id: target.request_id,
        result: Resolved::Found {
            kind: Kind::Instance { lineage, plan },
            space,
            entity: [6; 32],
            canonical: target.address,
        },
    };
    send(peer, 0, resolved.encode().unwrap()).await?;
    let request = Describe::decode(&binary(peer).await?).unwrap();
    let verb = Export {
        id: 18,
        name: "reset".into(),
        kind: ExportKind::Verb,
        rows: None,
        event: Some(event),
        result: Some(Type::Record(vec![])),
        callable: Some(Callable::Meets),
        ..query.clone()
    };
    let description = Described {
        origins: None,
        seq: 2,
        request_id: request.request_id,
        lineage,
        plan_hash: plan,
        system: false,
        exports: vec![query, verb],
        existence: None,
        indexes: vec![],
    };
    send(peer, 0, description.encode().unwrap()).await
}

#[tokio::test]
async fn handle_call_and_replay_report_a_lost_lease_without_rediscovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let handle = client.handle();
    let target = crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["reset".into()],
    )?;
    let id = [7; 32];
    let respond = async {
        describe_target(&mut peer, client.principal().digest()).await?;
        let signed = interaction::Signed::decode(&binary(&mut peer).await?).unwrap();
        let interaction::Body::Invoke(event) = signed.body else {
            panic!("Expected a signed verb call")
        };
        assert!(matches!(event.action, interaction::Action::Event(_)));
        assert_eq!(event.client_event_id, id);
        drop(peer);
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    let call = async {
        let error = handle
            .call(&target, json!({}), id, &mut |_| Ok(false))
            .await
            .unwrap_err();
        assert!(error.is_unreachable(), "{error}");
        assert!(!handle.is_connected());
        let error = handle.replay(id).await.unwrap_err();
        assert!(error.is_unreachable(), "{error}");
        Ok(())
    };
    tokio::try_join!(respond, call)?;
    Ok(())
}

#[tokio::test]
async fn a_refused_writing_session_leaves_the_previous_one() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (mut client, _peer) = journal_session(journal.clone()).await?;
    let (writer, _writer_peer) = journal_session(journal.clone()).await?;
    client.submit_through(Some(writer))?;
    let (mut other, _other_peer) = journal_session(journal).await?;
    other.branch = Some(1);
    assert!(client.submit_through(Some(other)).is_err());
    assert!(client.writer.is_some());
    client.submit_through(None)?;
    assert!(client.writer.is_none());
    Ok(())
}

/// Answers the resolution and description of a space, whose existence has
/// `label`.
async fn describe_space(peer: &mut Socket, space: Id, label: Option<Label>) -> Result<()> {
    use commonfabric_core_ir::plan::{LineageId, PlanHash};
    use commonfabric_core_protocol::{
        describe::{Describe, Described},
        outcome::ObservationLabel,
        resolve::{Kind, Resolve, Resolved, ResolvedMessage},
    };
    let target = Resolve::decode(&binary(peer).await?).unwrap();
    assert!(target.address.ends_with("/~space"), "{}", target.address);
    let (lineage, plan) = (LineageId([4; 32]), PlanHash([5; 32]));
    let resolved = ResolvedMessage {
        seq: 1,
        request_id: target.request_id,
        result: Resolved::Found {
            kind: Kind::Instance { lineage, plan },
            space,
            entity: [6; 32],
            canonical: target.address,
        },
    };
    send(peer, 0, resolved.encode().unwrap()).await?;
    let request = Describe::decode(&binary(peer).await?).unwrap();
    let description = Described {
        origins: None,
        seq: 2,
        request_id: request.request_id,
        lineage,
        plan_hash: plan,
        system: false,
        exports: vec![],
        existence: label.map(|label| ObservationLabel { id: 1, label }),
        indexes: vec![],
    };
    send(peer, 0, description.encode().unwrap()).await
}

#[tokio::test]
async fn the_label_of_a_space_is_the_one_the_server_states() -> Result<()> {
    let readers = Label {
        confidentiality: vec![vec![commonfabric_core_kernel::Atom::User("did:ada".into())]],
        ..Default::default()
    };
    for stated in [Some(Label::default()), Some(readers), None] {
        let dir = tempfile::tempdir()?;
        let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
        let row = crate::at(
            &client.home_address()?,
            crate::Entity::Row([6; 32]),
            vec!["items".into()],
        )?;
        let space = client.principal().digest();
        let respond = describe_space(&mut peer, space, stated.clone());
        let ask = async { Ok(client.space_label(&row).await.ok()) };
        // A space with no stated label is an error, not a public space.
        assert_eq!(tokio::try_join!(ask, respond)?.0, stated);
    }
    Ok(())
}

#[tokio::test]
async fn the_reading_session_learns_what_the_writing_one_is_not_told() -> Result<()> {
    use commonfabric_core_protocol::{
        outcome::{self, Disposition, Shown, Value},
        outcome_query::{OutcomeQuery, Settled, SettledState},
        protocol::{EventOutcome, FrameMessage, Outcome},
    };

    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    let (writer, mut writer_peer) = journal_session(journal.clone()).await?;
    client.submit_through(Some(writer))?;
    let instance = crate::at(&client.home_address()?, crate::Entity::Row([6; 32]), vec![])?;
    let verb = crate::at(&instance, crate::Entity::Row([6; 32]), vec!["reset".into()])?;
    let id = [7; 32];
    assert_eq!(client.journaled_target(id)?, None);
    let space = client.principal().digest();
    let receipt = |disposition| outcome::Outcome {
        event: Some(id.to_vec()),
        request: None,
        generation: 1,
        disposition,
        observation: None,
        not_kept: Default::default(),
    };
    let respond = async {
        describe_target(&mut peer, space).await?;
        let signed = interaction::Signed::decode(&binary(&mut writer_peer).await?).unwrap();
        let interaction::Body::Invoke(event) = signed.body else {
            panic!("Expected a signed verb call")
        };
        assert_eq!(event.client_event_id, id);
        let hidden = FrameMessage {
            seq: 1,
            replies: vec![EventOutcome {
                client_event_id: id.to_vec(),
                kind: Outcome::Receipt(Box::new(receipt(Disposition::Undisclosed))),
            }],
            ..Default::default()
        };
        send(&mut writer_peer, 0, hidden.encode_batch(1, &[]).unwrap()).await?;
        let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
        assert_eq!(query.client_event_id, id);
        let settled = Settled {
            seq: 3,
            request_id: query.request_id,
            state: SettledState::Found(receipt(Disposition::Committed {
                positions: Default::default(),
                result: Shown::Value(Value::Unit),
                minted: vec![],
            })),
        };
        send(&mut peer, 0, settled.encode().unwrap()).await
    };
    let call = async { client.call(&verb, json!({}), id, &mut |_| Ok(false)).await };
    let (outcome, ()) = tokio::try_join!(call, respond)?;
    assert_eq!(outcome["status"], "committed", "{outcome}");
    assert_eq!(client.journaled_target(id)?, Some(instance));
    assert!(journal.list(true)?.is_empty());
    Ok(())
}

/// Accepts a client of the deployment `server` at `listener` up to its `open`.
async fn accept_open(
    listener: &TcpListener,
    server: &SigningKey,
    person: &Credentials,
) -> Result<(Socket, (Open, interaction::Session))> {
    let authority = listener.local_addr()?.to_string();
    let description = signed_description(server, &authority, "/ws".into())?;
    serve_description(listener, &description).await?;
    let (mut peer, _) = accept_socket(listener).await?;
    let open = challenge_for(&authority, &mut peer, server, 1, person, None).await?;
    Ok((peer, open))
}

/// Accepts a client's session and, if it has a `writer`, a further session for
/// its writes.
async fn accept_session(
    listener: &TcpListener,
    server: &SigningKey,
    person: &Credentials,
    writer: bool,
) -> Result<Socket> {
    let (mut peer, open) = accept_open(listener, server, person).await?;
    welcome(&mut peer, server, open, person.signer.did(), 0, 60000).await?;
    if writer {
        let authority = listener.local_addr()?.to_string();
        assert_eq!(binary(&mut peer).await?, Further.encode());
        let open = challenge_for(&authority, &mut peer, server, 2, person, None).await?;
        welcome(&mut peer, server, open, person.signer.did(), 1, 60000).await?;
    }
    Ok(peer)
}

fn closing(reason: Closing, retry_after_ms: Option<u32>) -> Option<Control> {
    Some(Control::Closing {
        reason,
        retry_after_ms,
    })
}

/// How long a server that is away asks its clients to wait.
const AWAY_MS: u32 = 400;

/// Ends the session that sent a call, with `end` or without a message, and
/// answers the call on the client's next connection. The call goes through a
/// further session if the client has a `writer`. The server has recorded the
/// call if `recorded`, and is `away` for the client's first two attempts to
/// connect. Returns the time from the end to the next attempt.
async fn call_through_an_ended_session(
    writer: bool,
    recorded: bool,
    end: Option<Control>,
    away: bool,
) -> Result<Duration> {
    use commonfabric_core_protocol::{
        outcome::{self, Disposition, Shown, Value},
        outcome_query::{OutcomeQuery, Settled, SettledState},
        protocol::{EventOutcome, FrameMessage, Outcome},
    };

    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("ws://{}", listener.local_addr()?);
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    let receipt = || outcome::Outcome {
        event: Some(id.to_vec()),
        request: None,
        generation: 1,
        disposition: Disposition::Committed {
            positions: Default::default(),
            result: Shown::Value(Value::Unit),
            minted: vec![],
        },
        observation: None,
        not_kept: Default::default(),
    };
    let respond = async {
        let slot = u32::from(writer);
        let mut peer = accept_session(&listener, &server, &person, writer).await?;
        describe_target(&mut peer, person.signer.did().digest()).await?;
        let sent = binary(&mut peer).await?;
        let check_call = |bytes: &[u8]| {
            let signed = interaction::Signed::decode(bytes).unwrap();
            assert_eq!(signed.session_slot, slot as u16);
            let interaction::Body::Invoke(interaction::Invocation {
                action: interaction::Action::Event(event),
                ..
            }) = signed.body
            else {
                panic!("Expected a signed verb call")
            };
            assert_eq!(event.authority, interaction::Authority::Export);
        };
        check_call(&sent);
        let ended = Instant::now();
        if let Some(end) = end {
            send(&mut peer, slot, end.encode().unwrap()).await?;
        }
        drop(peer);
        if away {
            let (mut peer, _) = accept_open(&listener, &server, &person).await?;
            let refused = Control::Refused {
                reason: Refused::Unavailable,
                features: vec![],
                retry_after_ms: Some(AWAY_MS),
            };
            let refused_at = Instant::now();
            send(&mut peer, 0, refused.encode().unwrap()).await?;
            serve(&listener, "502 Bad Gateway", "").await?;
            assert!(refused_at.elapsed() >= Duration::from_millis(AWAY_MS.into()));
        }

        let mut peer = accept_session(&listener, &server, &person, writer).await?;
        let returned = ended.elapsed();
        // The session that reads asks before anything is sent again.
        let asked = binary(&mut peer).await?;
        assert_eq!(Routing::decode(&asked).unwrap().session, 0);
        let query = OutcomeQuery::decode(&asked).unwrap();
        assert_eq!(query.client_event_id, id);
        let state = if recorded {
            SettledState::Found(receipt())
        } else {
            SettledState::NotRecorded {
                trimmed_before_ms: 0,
            }
        };
        let settled = Settled {
            seq: 1,
            request_id: query.request_id,
            state,
        };
        send(&mut peer, 0, settled.encode().unwrap()).await?;
        if !recorded {
            let resent = binary(&mut peer).await?;
            check_call(&resent);
            let seq = if writer { 1 } else { 2 };
            let frame = FrameMessage {
                seq,
                replies: vec![EventOutcome {
                    client_event_id: id.to_vec(),
                    kind: Outcome::Receipt(Box::new(receipt())),
                }],
                ..Default::default()
            };
            send(&mut peer, slot, frame.encode_batch(1, &[]).unwrap()).await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((peer, returned))
    };
    let call = async {
        let mut client = Client::connect(&endpoint, person.clone(), journal.clone(), None).await?;
        if writer {
            let session = client.open_further_session(person.clone()).await?;
            client.submit_through(Some(session))?;
        }
        let verb = crate::at(
            &client.home_address()?,
            crate::Entity::Row([6; 32]),
            vec!["reset".into()],
        )?;
        let outcome = client
            .call(&verb, json!({}), id, &mut |_| Ok(false))
            .await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((client, outcome))
    };
    let both = async { tokio::try_join!(call, respond) };
    let ((client, outcome), (_peer, returned)) = timeout(TIMEOUT, both).await??;
    assert_eq!(outcome["status"], "committed", "{outcome}");
    assert!(client.is_connected());
    // Later writes go through a writing session of the new connection.
    assert_eq!(
        client.writer.as_ref().map(|w| w.is_connected()),
        writer.then_some(true)
    );
    assert!(journal.list(true)?.is_empty());
    Ok(returned)
}

#[tokio::test]
async fn call_10_a_lost_writing_session_learns_of_a_recorded_call() -> Result<()> {
    call_through_an_ended_session(true, true, None, false).await?;
    Ok(())
}

#[tokio::test]
async fn call_10_a_lost_writing_session_sends_an_unrecorded_call_again() -> Result<()> {
    call_through_an_ended_session(true, false, None, false).await?;
    Ok(())
}

#[tokio::test]
async fn conn_27_a_call_waits_out_an_announced_restart() -> Result<()> {
    let asked = Duration::from_millis(AWAY_MS.into());
    for writer in [false, true] {
        for recorded in [false, true] {
            let end = closing(Closing::Restart, Some(AWAY_MS));
            let returned = call_through_an_ended_session(writer, recorded, end, false).await?;
            assert!(returned >= asked, "{returned:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn conn_27_a_call_connects_again_after_its_session_expired() -> Result<()> {
    let end = closing(Closing::Expired, None);
    call_through_an_ended_session(false, false, end, false).await?;
    Ok(())
}

#[tokio::test]
async fn conn_27_a_call_waits_for_a_server_that_is_still_away() -> Result<()> {
    for end in [None, closing(Closing::Restart, Some(0))] {
        call_through_an_ended_session(false, false, end, true).await?;
    }
    Ok(())
}

/// Ends the session of a call with `end`. Checks that the client `prepare`
/// has set up returns that end and keeps the call. The server answers no new
/// connection. Returns how often the client tried to make one.
async fn call_that_stays_ended(end: Control, prepare: impl Fn(&mut Client)) -> Result<usize> {
    let Control::Closing { reason, .. } = &end else {
        panic!("Expected closing")
    };
    let reason = json!(reason);
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("ws://{}", listener.local_addr()?);
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let respond = async {
        let mut peer = accept_session(&listener, &server, &person, false).await?;
        describe_target(&mut peer, person.signer.did().digest()).await?;
        binary(&mut peer).await?;
        send(&mut peer, 0, end.encode().unwrap()).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(peer)
    };
    let call = async {
        let mut client = Client::connect(&endpoint, person.clone(), journal.clone(), None).await?;
        prepare(&mut client);
        let verb = crate::at(
            &client.home_address()?,
            crate::Entity::Row([6; 32]),
            vec!["reset".into()],
        )?;
        let result = client
            .call(&verb, json!({}), [7; 32], &mut |_| Ok(false))
            .await;
        Ok(result.unwrap_err())
    };
    let both = async { tokio::try_join!(call, respond) };
    let (error, _peer) = timeout(TIMEOUT, both).await??;
    let reply = &error.downcast_ref::<Failure>().unwrap().0;
    assert_eq!(reply["status"], "closing", "{reply}");
    assert_eq!(reply["reason"], reason, "{reply}");
    assert_eq!(journal.list(true)?.len(), 1);
    let listener = listener.into_std()?;
    let mut attempts = 0;
    loop {
        match listener.accept() {
            Ok(_) => attempts += 1,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(attempts),
            Err(error) => return Err(error.into()),
        }
    }
}

#[tokio::test]
async fn conn_27_other_ends_and_a_release_stay_errors() -> Result<()> {
    for end in [
        closing(Closing::Authority, Some(0)),
        closing(Closing::Features, Some(0)),
        closing(Closing::Restart, None),
    ] {
        assert_eq!(call_that_stays_ended(end.unwrap(), |_| ()).await?, 0);
    }
    Ok(())
}

#[tokio::test]
async fn conn_27_a_program_limits_the_wait_for_a_restart() -> Result<()> {
    let restart = |ms| closing(Closing::Restart, Some(ms)).unwrap();
    let max_wait = crate::BusyRetry::default().max_wait;
    let beyond = u32::try_from(max_wait.as_millis())? + 1;
    let no_retry = |client: &mut Client| client.set_busy_retry(None);
    assert_eq!(call_that_stays_ended(restart(beyond), |_| ()).await?, 0);
    assert_eq!(call_that_stays_ended(restart(0), no_retry).await?, 0);
    let manual = Client::manual_recovery;
    assert_eq!(call_that_stays_ended(restart(0), manual).await?, 0);
    Ok(())
}

#[tokio::test]
async fn conn_27_a_stalled_attempt_ends_within_the_limit() -> Result<()> {
    let stalled = |connect_timeout| {
        let restart = closing(Closing::Restart, Some(0)).unwrap();
        call_that_stays_ended(restart, move |client| {
            client.set_busy_retry(Some(crate::BusyRetry {
                max_wait: Duration::from_secs(3),
                jitter_pct: 0,
                ..Default::default()
            }));
            client.config = Arc::new(ClientConfig {
                connect_timeout,
                ..Default::default()
            });
        })
    };
    // The limit cuts off an attempt that could go on for longer.
    assert_eq!(stalled(TIMEOUT).await?, 1);
    // An attempt that times out before the limit is followed by another.
    assert!(stalled(Duration::from_millis(200)).await? > 1);
    Ok(())
}

/// Journals a call whose connection ends before the server answers it.
async fn cut_off_call(journal: &Journal, id: Id) -> Result<()> {
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    client.manual_recovery();
    let target = crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["reset".into()],
    )?;
    let space = client.principal().digest();
    let respond = async {
        describe_target(&mut peer, space).await?;
        binary(&mut peer).await?;
        drop(peer);
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    let call = async {
        let result = client
            .call(&target, json!({}), id, &mut |_| Ok(false))
            .await;
        assert!(result.is_err());
        Ok(())
    };
    tokio::try_join!(respond, call)?;
    Ok(())
}

#[tokio::test]
async fn only_a_proven_miss_can_be_retired() -> Result<()> {
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled, SettledState};

    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    cut_off_call(&journal, id).await?;
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    // The server has trimmed its history past the event, then has not.
    for (seq, trimmed_before_ms, proven) in [(1, crate::now() as i64 + 60_000, false), (2, 0, true)]
    {
        let respond = async {
            let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
            assert_eq!(query.client_event_id, id);
            let reply = Settled {
                seq,
                request_id: query.request_id,
                state: SettledState::NotRecorded { trimmed_before_ms },
            };
            send(&mut peer, 0, reply.encode().unwrap()).await
        };
        let (retirement, ()) = tokio::try_join!(client.retire(id), respond)?;
        assert!(journal.holds(id)?);
        match retirement {
            crate::Retirement::Kept(outcome) => {
                assert!(!proven);
                assert_eq!(outcome.json["status"], "unknowable");
                assert_eq!(journal.list(true)?.len(), 1);
            }
            crate::Retirement::Unrecorded(unrecorded) => {
                assert!(proven);
                unrecorded.remove()?;
                assert!(!journal.holds(id)?);
            }
        }
    }
    Ok(())
}

async fn query_field_name(slot: u32, binding: Option<u32>) -> Result<Option<String>> {
    use commonfabric_core_protocol::{
        protocol::{Dictionaries, FirstMessage},
        wire::Writer,
    };

    let dir = tempfile::tempdir()?;
    let (client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let target = crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["items".into()],
    )?;
    let respond = async {
        describe_target(&mut peer, client.principal().digest()).await?;
        let ClientMessage::Subscribe(sub) = ClientMessage::decode(&binary(&mut peer).await?)?
        else {
            panic!("Expected a query subscription")
        };
        assert_eq!(sub.view, 17);
        let mut rows = Writer::payload();
        // One baseline update in view 9 with field 1 present but unset.
        for word in [0, 1, 9, slot, 1] {
            rows.u32(word).unwrap();
        }
        rows.byte(2).unwrap();
        rows.bytes(&[8; 32]).unwrap();
        rows.byte(0).unwrap();
        rows.u32(1).unwrap();
        rows.u32(1).unwrap();
        rows.bytes(&[1, 0, 0]).unwrap();
        rows.u32(0).unwrap();
        rows.u32(0).unwrap();
        let mut dictionaries = Dictionaries::default();
        if let Some(export) = binding {
            dictionaries.identifiers.extend(sub.sub_id.to_le_bytes());
            dictionaries.identifiers.extend([6; 32]);
            dictionaries.identifiers.extend([5; 32]);
            dictionaries.identifiers.extend(export.to_le_bytes());
            dictionaries.identifiers.push(0);
        }
        let first = FirstMessage {
            seq: 3,
            sub_id: sub.sub_id,
            request_id: sub.request_id,
            positions: Default::default(),
            dictionaries,
            rows: rows.finish(),
            support_rows: vec![],
            changes: None,
        };
        send(&mut peer, 0, ServerMessage::First(first).encode()?).await
    };
    let read = async {
        let delivery = client.read_typed(&target, Default::default()).await?;
        let crate::TypedEdit::Update(row) = &delivery.changes[&(9, slot)][0] else {
            panic!("Expected a row")
        };
        Ok(row.fields[0].field_name.clone())
    };
    let ((), name) = tokio::try_join!(respond, read)?;
    Ok(name)
}

#[tokio::test]
async fn query_field_names_follow_the_bound_export_across_view_ids() -> Result<()> {
    assert_eq!(
        query_field_name(0, Some(17)).await?.as_deref(),
        Some("title")
    );
    assert_eq!(query_field_name(0, None).await?.as_deref(), Some("title"));
    assert_eq!(query_field_name(0, Some(18)).await?, None);
    assert_eq!(query_field_name(1, Some(17)).await?, None);
    Ok(())
}

/// Accepts one row socket, and returns it with the URL its client requested.
async fn accept_socket(listener: &TcpListener) -> Result<(Socket, String)> {
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    let (stream, _) = listener.accept().await?;
    let mut url = String::new();
    let socket = tokio_tungstenite::accept_hdr_async(
        MaybeTlsStream::Plain(stream),
        |request: &Request, mut reply: Response| {
            let host = request.headers()["host"].to_str().unwrap();
            url = format!("ws://{host}{}", request.uri());
            reply
                .headers_mut()
                .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
            Ok(reply)
        },
    )
    .await?;
    Ok((socket, url))
}

#[tokio::test]
async fn discovery_and_websocket_streams_disable_nagle() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let discovery = discovery_stream("127.0.0.1", address.port()).await?;
    assert!(discovery.nodelay()?);
    let _discovery_peer = listener.accept().await?;

    let url = format!("ws://{address}/ws");
    let (socket, _peer) = tokio::try_join!(
        connect_socket(&url, ClientConfig::default().tls()?),
        accept_socket(&listener)
    )?;
    assert!(socket.get_ref().get_ref().nodelay()?);
    Ok(())
}

#[tokio::test]
async fn an_idle_websocket_probes_for_a_peer_that_vanished() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/ws", listener.local_addr()?);
    let (socket, _peer) = tokio::try_join!(
        connect_socket(&url, ClientConfig::default().tls()?),
        accept_socket(&listener)
    )?;
    let tcp = SockRef::from(socket.get_ref().get_ref());
    assert!(tcp.keepalive()?);
    let longest =
        tcp.tcp_keepalive_time()? + tcp.tcp_keepalive_interval()? * tcp.tcp_keepalive_retries()?;
    assert!(longest <= TIMEOUT, "{longest:?}");
    Ok(())
}

/// Each busy wait the client reports.
fn notices(client: &mut Client) -> Arc<std::sync::Mutex<Vec<crate::BusyNotice>>> {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    client.on_busy(move |notice| sink.lock().unwrap().push(*notice));
    seen
}

/// A call's full reply in a frame of its own.
fn event_reply(seq: u64, id: Id, kind: commonfabric_core_protocol::protocol::Outcome) -> Vec<u8> {
    use commonfabric_core_protocol::protocol::{EventOutcome, FrameMessage};
    let frame = FrameMessage {
        seq,
        replies: vec![EventOutcome {
            client_event_id: id.to_vec(),
            kind,
        }],
        ..Default::default()
    };
    ServerMessage::Frame(frame).encode().unwrap()
}

fn committed() -> commonfabric_core_protocol::protocol::Outcome {
    use commonfabric_core_protocol::outcome::{Disposition, Outcome, Positions, Shown, Value};
    commonfabric_core_protocol::protocol::Outcome::Receipt(Box::new(Outcome {
        event: None,
        request: None,
        generation: 1,
        disposition: Disposition::Committed {
            positions: Positions {
                space: 1,
                user: None,
            },
            result: Shown::Value(Value::Unit),
            minted: vec![],
        },
        not_kept: vec![],
        observation: None,
    }))
}

/// The client event ID of the signed call the peer receives next.
async fn signed_call(peer: &mut Socket) -> Result<Vec<u8>> {
    let signed = interaction::Signed::decode(&binary(peer).await?).unwrap();
    let interaction::Body::Invoke(event) = signed.body else {
        panic!("Expected a signed verb call")
    };
    Ok(event.client_event_id)
}

#[tokio::test]
async fn a_busy_call_is_resent_with_its_event_id_after_the_requested_delay() -> Result<()> {
    use commonfabric_core_protocol::protocol::Outcome;
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    let seen = notices(&mut client);
    let handle = client.handle();
    let target = crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["reset".into()],
    )?;
    let id = [7; 32];
    let respond = async {
        describe_target(&mut peer, client.principal().digest()).await?;
        for seq in [3, 4] {
            assert_eq!(signed_call(&mut peer).await?, id);
            let busy = Outcome::Busy { retry_after_ms: 40 };
            send(&mut peer, 0, event_reply(seq, id, busy)).await?;
        }
        assert_eq!(signed_call(&mut peer).await?, id);
        send(&mut peer, 0, event_reply(5, id, committed())).await
    };
    let mut confirmations = 0;
    let started = std::time::Instant::now();
    let call = async {
        let reply = handle
            .call(&target, json!({}), id, &mut |_| {
                confirmations += 1;
                Ok(true)
            })
            .await?;
        Ok(reply)
    };
    let ((), reply) = timeout(TIMEOUT, async { tokio::try_join!(respond, call) }).await??;
    assert_eq!(reply["status"], "committed", "{reply}");
    assert!(started.elapsed() >= Duration::from_millis(80));
    // An unreviewed verb never invokes the confirmation callback.
    assert_eq!(confirmations, 0);
    assert!(journal.list(true)?.is_empty());
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter()
            .map(|n| (n.kind, n.retry_after_ms, n.attempt))
            .collect::<Vec<_>>(),
        [
            (crate::BusyKind::Write, 40, 1),
            (crate::BusyKind::Write, 40, 2)
        ]
    );
    assert!(seen.iter().all(|n| n.wait >= Duration::from_millis(40)));
    Ok(())
}

#[tokio::test]
async fn a_busy_create_is_resent_after_the_requested_delay() -> Result<()> {
    use commonfabric_core_protocol::space::{Create, CreateResult, Created};
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    let seen = notices(&mut client);
    let id = [3; 32];
    let respond = async {
        let first = Create::decode(&binary(&mut peer).await?).unwrap();
        let busy = Created {
            seq: 1,
            request_id: first.request_id,
            result: CreateResult::Busy { retry_after_ms: 40 },
        };
        send(&mut peer, 0, busy.encode().unwrap()).await?;
        let again = Create::decode(&binary(&mut peer).await?).unwrap();
        assert_eq!(first.genesis, again.genesis);
        let reply = Created {
            seq: 2,
            request_id: again.request_id,
            result: CreateResult::Created {
                space_id: again.genesis.space_id,
                generation: 1,
                space_instance: [4; 32],
            },
        };
        send(&mut peer, 0, reply.encode().unwrap()).await
    };
    let started = std::time::Instant::now();
    let (reply, ()) = timeout(TIMEOUT, async {
        tokio::try_join!(client.create(true, None, id), respond)
    })
    .await??;
    assert_eq!(reply["status"], "committed", "{reply}");
    assert!(started.elapsed() >= Duration::from_millis(40));
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(journal.list(true)?.is_empty());
    Ok(())
}

/// Answers the next resolution: unavailable for `retry_after_ms`, or found.
async fn resolution(peer: &mut Socket, seq: u64, busy: Option<u32>) -> Result<()> {
    use commonfabric_core_protocol::resolve::{Kind, Resolve, Resolved, ResolvedMessage};
    let request = Resolve::decode(&binary(peer).await?).unwrap();
    let address = commonfabric_core_address::parse_strict(&request.address)?;
    let result = match busy {
        Some(retry_after_ms) => Resolved::Unavailable { retry_after_ms },
        None => Resolved::Found {
            kind: Kind::Space,
            space: crate::space(&address)?,
            entity: [0; 32],
            canonical: request.address,
        },
    };
    let reply = ResolvedMessage {
        seq,
        request_id: request.request_id,
        result,
    };
    send(peer, 0, reply.encode().unwrap()).await
}

#[tokio::test]
async fn an_unavailable_resolution_is_asked_again_after_the_requested_delay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let seen = notices(&mut client);
    let address = client.home_address()?;
    let respond = async {
        resolution(&mut peer, 1, Some(40)).await?;
        resolution(&mut peer, 2, None).await
    };
    let started = std::time::Instant::now();
    let mut resolver = client.clone();
    let (reply, ()) = timeout(TIMEOUT, async {
        tokio::try_join!(resolver.resolve(&address), respond)
    })
    .await??;
    assert_eq!(reply["status"], "found", "{reply}");
    assert!(started.elapsed() >= Duration::from_millis(40));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].kind, crate::BusyKind::Read);
    Ok(())
}

#[tokio::test]
async fn waiting_stops_before_it_would_overrun_the_budget() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let seen = notices(&mut client);
    // The waits are the requested delay times 1, 2 and 4: 10 ms, 20 ms and
    // 59,980 ms. The third is within the budget alone, but not after the 30 ms
    // that the first two take.
    client.set_busy_retry(Some(crate::BusyRetry {
        max_wait: Duration::from_secs(60),
        min_delay: Duration::from_millis(10),
        max_delay: Duration::from_secs(60),
        jitter_pct: 0,
    }));
    let address = client.home_address()?;
    let respond = async {
        for (seq, delay) in [(1, 10), (2, 10), (3, 14_995)] {
            resolution(&mut peer, seq, Some(delay)).await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    let started = std::time::Instant::now();
    let resolve = async { Ok(client.handle().resolve(&address).await) };
    let (result, ()) = timeout(TIMEOUT, async { tokio::try_join!(resolve, respond) }).await??;
    let error = result.unwrap_err();
    assert!(error.is_busy(), "{error:?}");
    assert_eq!(error.retry_after_ms(), Some(14_995));
    assert!(started.elapsed() >= Duration::from_millis(30));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].wait, Duration::from_millis(10));
    assert_eq!(seen[1].wait, Duration::from_millis(20));
    Ok(())
}

#[tokio::test]
async fn without_retries_the_first_busy_reply_returns_and_the_call_stays_journaled() -> Result<()> {
    use commonfabric_core_protocol::protocol::Outcome;
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    let seen = notices(&mut client);
    client.set_busy_retry(None);
    let address = client.home_address()?;
    let target = crate::at(&address, crate::Entity::Row([6; 32]), vec!["reset".into()])?;
    let id = [7; 32];
    let respond = async {
        describe_target(&mut peer, client.principal().digest()).await?;
        assert_eq!(signed_call(&mut peer).await?, id);
        let busy = Outcome::Busy {
            retry_after_ms: 1_000,
        };
        send(&mut peer, 0, event_reply(3, id, busy)).await?;
        resolution(&mut peer, 4, Some(1_000)).await
    };
    let handle = client.handle();
    let requests = async {
        let reply = handle
            .call(&target, json!({}), id, &mut |_| Ok(false))
            .await?;
        let error = handle.resolve(&address).await.unwrap_err();
        assert!(error.is_busy(), "{error:?}");
        Ok(reply)
    };
    let started = std::time::Instant::now();
    let (reply, ()) = timeout(TIMEOUT, async { tokio::try_join!(requests, respond) }).await??;
    assert_eq!(reply["status"], "busy", "{reply}");
    assert_eq!(reply["retry_after_ms"], 1_000);
    assert!(started.elapsed() < Duration::from_millis(1_000));
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(journal.list(true)?.len(), 1);
    Ok(())
}

/// A baseline of one row for subscription `sub`.
fn baseline(seq: u64, sub: &commonfabric_core_protocol::protocol::SubscribeMessage) -> Vec<u8> {
    use commonfabric_core_protocol::{protocol::FirstMessage, wire::Writer};
    let mut rows = Writer::payload();
    for word in [0, 1, 9, 0, 1] {
        rows.u32(word).unwrap();
    }
    rows.byte(2).unwrap();
    rows.bytes(&[8; 32]).unwrap();
    rows.byte(0).unwrap();
    rows.u32(1).unwrap();
    rows.u32(1).unwrap();
    rows.bytes(&[1, 0, 0]).unwrap();
    rows.u32(0).unwrap();
    rows.u32(0).unwrap();
    let first = FirstMessage {
        seq,
        sub_id: sub.sub_id,
        request_id: sub.request_id,
        positions: Default::default(),
        dictionaries: Default::default(),
        rows: rows.finish(),
        support_rows: vec![],
        changes: None,
    };
    ServerMessage::First(first).encode().unwrap()
}

async fn subscription(
    peer: &mut Socket,
) -> Result<commonfabric_core_protocol::protocol::SubscribeMessage> {
    let ClientMessage::Subscribe(sub) = ClientMessage::decode(&binary(peer).await?)? else {
        panic!("Expected a subscription")
    };
    Ok(sub)
}

#[tokio::test]
async fn a_subscription_ended_as_busy_resumes_with_a_fresh_baseline() -> Result<()> {
    use commonfabric_core_protocol::protocol::{Refusal, RefusalMessage};
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let seen = notices(&mut client);
    let target = crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["items".into()],
    )?;
    let respond = async {
        describe_target(&mut peer, client.principal().digest()).await?;
        let sub = subscription(&mut peer).await?;
        send(&mut peer, 0, baseline(3, &sub)).await?;
        let ended = RefusalMessage {
            seq: 4,
            sub_id: sub.sub_id,
            request_id: sub.request_id,
            // Well above the loopback's own delays.
            reason: Refusal::Busy {
                retry_after_ms: 200,
            },
        };
        send(&mut peer, 0, ServerMessage::Refusal(ended).encode()?).await?;
        let ended_at = std::time::Instant::now();
        let again = subscription(&mut peer).await?;
        let waited = ended_at.elapsed();
        assert_ne!(again.sub_id, sub.sub_id);
        assert_eq!((again.view, &again.instance), (sub.view, &sub.instance));
        send(&mut peer, 0, baseline(5, &again)).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(waited)
    };
    let follow = async {
        let mut handle = client.follow_handle(&target, Default::default()).await?;
        assert!(!handle.next().await?.delta);
        let resumed = handle.next().await?;
        assert!(!resumed.delta, "a fresh baseline");
        assert_eq!(resumed.changes.len(), 1);
        Ok(())
    };
    let (waited, ()) = timeout(TIMEOUT, async { tokio::try_join!(respond, follow) }).await??;
    // Not resubscribed sooner than the deployment asked.
    assert!(waited >= Duration::from_millis(200), "{waited:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter().map(|n| (n.kind, n.attempt)).collect::<Vec<_>>(),
        [(crate::BusyKind::Follow, 1)]
    );
    Ok(())
}

/// A baseline of `ids`, whose rows have no value in their one column.
fn listed(
    seq: u64,
    sub: &commonfabric_core_protocol::protocol::SubscribeMessage,
    ids: &[u8],
    more: bool,
) -> Vec<u8> {
    use commonfabric_core_protocol::{
        protocol::{Dictionaries, FirstMessage},
        wire::Writer,
    };
    let mut rows = Writer::payload();
    for word in [0, 1, 17, 0, 2 * ids.len() as u32] {
        rows.u32(word).unwrap();
    }
    for (id, at) in ids.iter().zip(0..) {
        rows.byte(1).unwrap();
        rows.bytes(&[*id; 32]).unwrap();
        rows.u32(at).unwrap();
        rows.byte(2).unwrap();
        rows.bytes(&[*id; 32]).unwrap();
        rows.byte(0).unwrap();
        rows.u32(1).unwrap();
        rows.u32(1).unwrap();
        rows.bytes(&[1, 0, 0]).unwrap();
        rows.u32(0).unwrap();
        rows.u32(0).unwrap();
    }
    let mut dictionaries = Dictionaries::default();
    dictionaries.identifiers.extend(sub.sub_id.to_le_bytes());
    dictionaries.identifiers.extend([6; 32]);
    dictionaries.identifiers.extend([5; 32]);
    dictionaries.identifiers.extend(17u32.to_le_bytes());
    dictionaries.identifiers.push(more.into());
    let first = FirstMessage {
        seq,
        sub_id: sub.sub_id,
        request_id: sub.request_id,
        positions: Default::default(),
        dictionaries,
        rows: rows.finish(),
        support_rows: vec![],
        changes: None,
    };
    ServerMessage::First(first).encode().unwrap()
}

/// Reads, or follows, a list of `ids` that the simulated server describes as `export`.
async fn listed_items(
    export: commonfabric_core_protocol::describe::Export,
    ids: &[u8],
    more: bool,
    follow: bool,
) -> Result<crate::ClientResult<crate::Items>> {
    let dir = tempfile::tempdir()?;
    let (client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let list = crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["items".into()],
    )?;
    let respond = async {
        describe_export(&mut peer, client.principal().digest(), export).await?;
        let sub = subscription(&mut peer).await?;
        assert_eq!(sub.window.count, client.limits.window);
        send(&mut peer, 0, listed(3, &sub, ids, more)).await
    };
    let read = async {
        Ok(match follow {
            true => client.follow_list(&list).await?.next().await,
            false => client.read_list(&list).await,
        })
    };
    let ((), items) = timeout(TIMEOUT, async { tokio::try_join!(respond, read) }).await??;
    Ok(items)
}

#[tokio::test]
async fn a_list_is_read_whole_or_refused() -> Result<()> {
    use commonfabric_core_protocol::describe::ExportKind;
    let output = commonfabric_core_protocol::describe::Export {
        kind: ExportKind::Output,
        ..items_query()
    };
    for follow in [false, true] {
        for ids in [&[][..], &[8, 9]] {
            let items = listed_items(output.clone(), ids, false, follow).await??;
            let item = Some(crate::TypedValue::Record(Default::default()));
            assert_eq!(items, vec![item; ids.len()]);
        }
        let longer = listed_items(output.clone(), &[8, 9], true, follow).await?;
        assert!(
            matches!(longer, Err(crate::ClientError::Usage(_))),
            "{longer:?}"
        );
        // The columns of a query have no names.
        let query = listed_items(items_query(), &[8], false, follow).await?;
        assert!(
            matches!(query, Err(crate::ClientError::Protocol(_))),
            "{query:?}"
        );
    }
    Ok(())
}

/// Serves `description` to one request.
async fn serve_description(listener: &TcpListener, description: &Json) -> Result<()> {
    serve(listener, "200 OK", &description.to_string()).await
}

/// Answers one request with `status` and `text`.
async fn serve(listener: &TcpListener, status: &str, text: &str) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut stream, _) = listener.accept().await?;
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await?);
    }
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    stream.write_all(reply.as_bytes()).await?;
    Ok(())
}

/// Serves the description that `describe` makes for the listener's
/// authority to one request, and returns what discovery makes of it.
async fn discovered(describe: impl FnOnce(&str) -> Json) -> Result<Json> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let authority = listener.local_addr()?.to_string();
    let description = describe(&authority);
    let config = ClientConfig::default();
    let (result, served) = tokio::join!(
        discover(&authority, false, &config),
        serve_description(&listener, &description)
    );
    served?;
    result
}

#[tokio::test]
async fn discovery_refuses_a_description_requiring_an_unknown_feature_before_its_signature()
-> Result<()> {
    let server = SigningKey::from_seed(&[3; 32]);
    // The signature is in a form no client reads.
    let error = discovered(|_| {
        json!({
            "identity": server.did().as_str(),
            "requires": ["base", "later", "newer"],
            "signature": "unreadable",
        })
    })
    .await
    .unwrap_err();
    let Some(Failure(refusal)) = error.downcast_ref() else {
        panic!("Expected a refusal, not {error}")
    };
    assert_eq!(
        *refusal,
        json!({
            "status": "refused", "reason": "update-required", "features": ["later", "newer"],
            "retry_after_ms": null,
        })
    );
    Ok(())
}

/// Only a proxy's report that it found no deployment is a lost connection.
#[tokio::test]
async fn discovery_through_a_proxy_reports_a_deployment_it_cannot_reach() -> Result<()> {
    for (status, unreachable) in [
        ("502 Bad Gateway", true),
        ("503 Service Unavailable", true),
        ("504 Gateway Timeout", true),
        ("500 Internal Server Error", false),
        ("403 Forbidden", false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let authority = listener.local_addr()?.to_string();
        let config = ClientConfig::default();
        let (result, served) = tokio::join!(
            discover(&authority, false, &config),
            serve(&listener, status, "")
        );
        served?;
        let error = result.unwrap_err();
        assert_eq!(
            ClientError::is_lost_connection(error.as_ref()),
            unreachable,
            "{error}"
        );
        assert!(
            error
                .to_string()
                .ends_with(&format!("Server returned {status}"))
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_refusal_of_any_other_request_is_not_a_lost_connection() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let authority = listener.local_addr()?.to_string();
    let config = ClientConfig::default();
    let request = Request::post("/api/upload")
        .header("host", &authority)
        .body(Full::default())?;
    let (result, served) = tokio::join!(
        http(&authority, false, &config, request),
        serve(&listener, "503 Service Unavailable", "")
    );
    served?;
    let error = result.unwrap_err();
    assert!(!ClientError::is_lost_connection(error.as_ref()), "{error}");
    Ok(())
}

#[tokio::test]
async fn discovery_rejects_a_description_without_its_requirements() -> Result<()> {
    let server = SigningKey::from_seed(&[3; 32]);
    let error = discovered(|authority| {
        let mut description = json!({"identity": server.did().as_str()});
        commonfabric_core_protocol::lifecycle::sign_description(
            &server,
            authority,
            &mut description,
        )
        .unwrap();
        description
    })
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "Invalid description requirements");
    Ok(())
}

#[tokio::test]
async fn discovery_verifies_a_description_requiring_only_understood_features() -> Result<()> {
    let server = SigningKey::from_seed(&[3; 32]);
    let error = discovered(|_| {
        json!({
            "identity": server.did().as_str(),
            "requires": UNDERSTANDS,
            "signature": "unreadable",
        })
    })
    .await
    .unwrap_err();
    assert_eq!(
        error.downcast_ref::<commonfabric_core_identity::IdentityError>(),
        Some(&commonfabric_core_identity::IdentityError::InvalidSignature)
    );
    let description = discovered(|authority| {
        let mut description = json!({
            "identity": server.did().as_str(),
            "requires": UNDERSTANDS,
        });
        commonfabric_core_protocol::lifecycle::sign_description(
            &server,
            authority,
            &mut description,
        )
        .unwrap();
        description
    })
    .await?;
    assert_eq!(description["identity"], server.did().as_str());
    Ok(())
}

fn resolved(origin: &str, location: &str, pinned: bool) -> Option<String> {
    socket_url(&origin.parse().unwrap(), location, pinned)
}

#[test]
fn a_socket_path_stays_on_the_deployment_origin() {
    for pinned in [false, true] {
        for (origin, expected) in [
            ("wss://server.invalid", "wss://server.invalid/api/socket"),
            ("ws://127.0.0.1:8090/ws", "ws://127.0.0.1:8090/api/socket"),
            ("ws://[::1]:8090/", "ws://[::1]:8090/api/socket"),
        ] {
            assert_eq!(
                resolved(origin, "/api/socket", pinned).as_deref(),
                Some(expected)
            );
        }
    }
}

#[test]
fn an_unpinned_socket_stays_on_the_deployment_host_or_its_subdomains() {
    for (origin, location) in [
        ("wss://server.invalid", "wss://ws.server.invalid/api/socket"),
        ("wss://server.invalid", "wss://a.b.server.invalid/"),
        ("wss://server.invalid", "wss://server.invalid:8443/ws"),
        ("wss://Server.invalid", "wss://ws.sERVER.invalid/ws"),
        ("ws://127.0.0.1:8090", "ws://127.0.0.1:8091/ws"),
        ("ws://[::1]:8090", "ws://[::1]:8091/ws"),
    ] {
        assert_eq!(resolved(origin, location, false).as_deref(), Some(location));
    }
    for (origin, location) in [
        ("wss://server.invalid", "wss://other.invalid/ws"),
        ("wss://server.invalid", "wss://evilserver.invalid/ws"),
        (
            "wss://server.invalid",
            "wss://server.invalid.other.invalid/ws",
        ),
        ("wss://ws.server.invalid", "wss://server.invalid/ws"),
        ("ws://127.0.0.1:8090", "ws://127.0.0.2:8090/ws"),
        ("ws://127.0.0.1:8090", "ws://ws.127.0.0.1:8090/ws"),
    ] {
        assert_eq!(resolved(origin, location, false), None, "{location}");
        // The pin vouches for the deployment that signed the location.
        assert_eq!(resolved(origin, location, true).as_deref(), Some(location));
    }
}

#[test]
fn a_socket_keeps_the_transport_security_of_the_deployment() {
    for (location, secure, plain) in [
        (
            "wss://ws.server.invalid/ws",
            true,
            "wss://ws.server.invalid/ws",
        ),
        (
            "https://ws.server.invalid/ws",
            true,
            "wss://ws.server.invalid/ws",
        ),
        (
            "ws://ws.server.invalid/ws",
            false,
            "ws://ws.server.invalid/ws",
        ),
        (
            "http://ws.server.invalid/ws",
            false,
            "ws://ws.server.invalid/ws",
        ),
    ] {
        for pinned in [false, true] {
            assert_eq!(
                resolved("wss://server.invalid", location, pinned).as_deref(),
                secure.then_some(plain)
            );
            assert_eq!(
                resolved("ws://server.invalid", location, pinned).as_deref(),
                Some(plain)
            );
        }
    }
}

#[test]
fn a_malformed_or_decorated_socket_is_refused_even_when_pinned() {
    for location in [
        "",
        "ws",
        "ws.server.invalid",
        "//ws.server.invalid/ws",
        "//evil.test/ws",
        "ftp://ws.server.invalid/ws",
        "wss://",
        "wss:///ws",
        "wss://ws server.invalid/ws",
        "wss://user@ws.server.invalid/ws",
        "wss://user:pass@ws.server.invalid/ws",
        "wss://ws.server.invalid@evil.test/ws",
        "wss://ws.server.invalid:port/ws",
        "wss://ws.server.invalid:0/ws",
        "wss://ws.server.invalid:65536/ws",
        "wss://ws.server.invalid/ws?token=1",
        "wss://ws.server.invalid/ws#fragment",
        "/ws?token=1",
        "/ws#fragment",
    ] {
        for pinned in [false, true] {
            assert_eq!(
                resolved("wss://server.invalid", location, pinned),
                None,
                "{location}"
            );
        }
    }
    assert_eq!(resolved("https://server.invalid", "/ws", true), None);
}

/// Connects to a deployment whose signed description has `socket`, and
/// returns the error of the refused attempt.
async fn refused_socket(socket: Json) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let authority = listener.local_addr()?.to_string();
    let description = signed_description(&SigningKey::from_seed(&[2; 32]), &authority, socket)?;
    let endpoint = format!("ws://{authority}");
    let (client, served) = tokio::join!(
        Client::connect(
            &endpoint,
            Arc::new(credentials(1)),
            Journal(Default::default()),
            None,
        ),
        serve_description(&listener, &description)
    );
    served?;
    match client {
        Ok(_) => Err("Expected a refused socket".into()),
        Err(error) => Ok(error.to_string()),
    }
}

fn signed_description(server: &SigningKey, authority: &str, socket: Json) -> Result<Json> {
    let mut description = json!({
        "identity": server.did().as_str(),
        "requires": ["base"],
        "socket": socket,
    });
    commonfabric_core_protocol::lifecycle::sign_description(server, authority, &mut description)?;
    Ok(description)
}

#[tokio::test]
async fn connecting_refuses_a_missing_or_unrelated_socket() -> Result<()> {
    assert_eq!(
        refused_socket(Json::Null).await?,
        "Missing deployment socket"
    );
    assert_eq!(
        refused_socket("ws://other.invalid/ws".into()).await?,
        "Unexpected deployment socket"
    );
    Ok(())
}

#[tokio::test]
async fn a_session_on_another_host_authenticates_the_deployment_authority() -> Result<()> {
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(Credentials {
        deployment: Some(server.did().clone()),
        ..credentials(1)
    });
    let discovery = TcpListener::bind("127.0.0.1:0").await?;
    let sockets = TcpListener::bind("127.0.0.1:0").await?;
    let authority = discovery.local_addr()?.to_string();
    let url = format!("ws://localhost:{}/api/socket", sockets.local_addr()?.port());
    let description = signed_description(&server, &authority, url.as_str().into())?;
    let endpoint = format!("ws://{authority}");
    let deployment = async {
        serve_description(&discovery, &description).await?;
        let (mut peer, requested) = accept_socket(&sockets).await?;
        assert_eq!(requested, url);
        let opened = challenge_for(&authority, &mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, opened, person.signer.did(), 0, 60000).await?;
        Ok(peer)
    };
    let (client, _peer) = tokio::try_join!(
        Client::connect(&endpoint, person.clone(), Journal(Default::default()), None),
        deployment
    )?;
    assert_eq!(client.endpoint, endpoint);
    assert_eq!(client.authority.to_string(), authority);
    Ok(())
}

/// The peer answers nothing, so only the bound lets through a further request.
#[tokio::test]
async fn a_session_leaves_room_in_the_mailbox_of_its_server() -> Result<()> {
    let (client, _peer) = journal_session(Journal(Default::default())).await?;
    let bytes =
        ClientMessage::Unsubscribe(commonfabric_core_protocol::protocol::UnsubscribeMessage {
            sub_id: 1,
        })
        .encode()?;
    let mut waiting = Vec::new();
    for id in 1..=routes::MAX_UNANSWERED as u32 {
        waiting.push(
            client
                .start_request(Key::Request(id), bytes.clone(), false)
                .await?,
        );
    }
    let mut next = Box::pin(client.start_request(Key::Request(100), bytes.clone(), false));
    assert!(futures_util::poll!(&mut next).is_pending());
    drop(waiting.pop());
    next.await?;
    Ok(())
}

#[tokio::test]
async fn request_lists_stay_on_the_authenticated_deployment() -> Result<()> {
    use crate::{Address, Entity, Read};
    use commonfabric_core_protocol::argument::{Argument, encode_parameters};

    let (mut client, _peer) = journal_session(Journal(Default::default())).await?;
    let elsewhere = Address::new(
        Authority::new("other.test", None)?,
        client.requester_home()?.space().map(str::to_owned),
        Some(Entity::SpaceInstance),
        vec!["requests".into()],
    )?;
    let list = Read::all_requests();
    let history = Read::request_history();
    assert_eq!(
        list.parameters,
        encode_parameters(&[Argument::Bool(true)]).unwrap()
    );
    assert_eq!(
        history.parameters,
        encode_parameters(&[Argument::Bool(true), Argument::Bool(true)]).unwrap()
    );
    let err = client.read(&elsewhere, list).await.unwrap_err();
    assert!(err.to_string().contains("another deployment"), "{err}");
    let err = client
        .follow(&elsewhere, history, |_| panic!("unexpected row"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("another deployment"), "{err}");
    Ok(())
}

mod unknown;
